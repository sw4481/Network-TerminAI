//! Isolated native composition tests; synthetic source, no application data/keychain.
#![cfg(unix)]
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
#[expect(
    dead_code,
    reason = "This flow borrows VaultLock without session consumers"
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
    expect(
        unused_imports,
        reason = "Flow harness omits the review transport consumer"
    )
)]
#[expect(
    dead_code,
    reason = "Flow harness borrows controller without review transport consumers"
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

#[cfg(test)]
mod tests {
    use super::*;
    use artifact_service::{Publication, Service};
    use artifact_store::Owner;
    use bootstrap::{Kind, Start, State};
    use bootstrap_flow::SourceFlow;
    use parking_lot::Mutex;
    use rusqlite::Connection;
    use std::{
        path::PathBuf,
        sync::{atomic::AtomicBool, Arc},
        time::Duration,
    };
    use zeroize::Zeroizing;
    const SOURCE: &[u8] = b"config vdom\nedit blue\nconfig firewall address\n edit FLOW_CONFIG_SENTINEL\n  set subnet 192.0.2.1 255.255.255.255\n next\nend\nnext\nend\n";
    fn runtime() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("sidecar/.venv/bin/python")
    }
    fn limits() -> controller::Timeouts {
        controller::Timeouts {
            startup: Duration::from_secs(10),
            overall: Duration::from_secs(20),
        }
    }
    fn start() -> Start<'static> {
        Start {
            project_id: "p",
            snapshot_id: "s",
            source_artifact_id: "source",
            kind: Kind::Discover,
            analysis_inputs_artifact_id: None,
            parent: None,
        }
    }
    struct Fixture {
        root: tempfile::TempDir,
        db: Arc<Mutex<Connection>>,
        meta: artifact_store::Store,
        boot: bootstrap::Store,
        vault: Arc<vault::VaultLock>,
    }
    impl Fixture {
        fn new() -> Self {
            use std::os::unix::fs::PermissionsExt;
            let root = tempfile::Builder::new()
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap();
            let c = Connection::open(root.path().join("metadata.sqlite")).unwrap();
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
            f.service()
                .publish(
                    &Publication {
                        project_id: "p",
                        artifact_id: "source",
                        owner_id: "s",
                        owner_kind: Owner::Snapshot,
                        format: "source_text",
                        format_version: 1,
                    },
                    SOURCE,
                    None,
                    &AtomicBool::new(false),
                )
                .unwrap();
            f.meta.record_snapshot("p", "s", "source").unwrap();
            f
        }
        fn service(&self) -> Service {
            Service::new(
                self.meta.clone(),
                artifact_files::Store::new(self.root.path().join("protected")).unwrap(),
                self.vault.clone(),
            )
        }
        fn flow(&self, controller: controller::Controller) -> SourceFlow {
            SourceFlow::new(
                self.db.clone(),
                artifact_files::Store::new(self.root.path().join("protected")).unwrap(),
                self.vault.clone(),
                controller,
            )
            .unwrap()
        }
        fn assert_no_plaintext(&self) {
            fn scan(p: &std::path::Path) {
                for e in std::fs::read_dir(p).unwrap() {
                    let p = e.unwrap().path();
                    if p.is_dir() {
                        scan(&p);
                    } else {
                        let b = std::fs::read(p).unwrap();
                        assert!(!b
                            .windows(b"FLOW_CONFIG_SENTINEL".len())
                            .any(|w| w == b"FLOW_CONFIG_SENTINEL"));
                    }
                }
            }
            scan(self.root.path());
        }
    }
    // Trusted code-only executable fixture, never a configurable production worker.
    struct Peer {
        root: tempfile::TempDir,
        executable: PathBuf,
    }
    impl Peer {
        fn new(mode: &str) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let root = tempfile::Builder::new()
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap();
            let executable = root.path().join("trusted-peer");
            let script = format!(
                "#!{} -I\nimport sys\nsys.dont_write_bytecode=True\nMODE={}\nRELEASE={}\n{}",
                runtime().canonicalize().unwrap().display(),
                serde_json::to_string(mode).unwrap(),
                serde_json::to_string(root.path().join("release").to_str().unwrap()).unwrap(),
                PEER
            );
            std::fs::write(&executable, script).unwrap();
            std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
            Self { root, executable }
        }
        fn controller(&self) -> controller::Controller {
            controller::Controller::new(self.executable.clone()).unwrap()
        }
        fn release(&self) {
            std::fs::write(self.root.path().join("release"), b"1").unwrap();
        }
    }
    impl Drop for Peer {
        fn drop(&mut self) {
            let _ = std::fs::write(self.root.path().join("release"), b"1");
        }
    }
    const PEER: &str = r#"
import json, struct, hashlib, os, signal, time
signal.alarm(30)
def read(n):
    b=b''
    while len(b)<n:
        v=sys.stdin.buffer.read(n-len(b))
        if not v: raise SystemExit(4)
        b+=v
    return b
def frame():
    h=read(13)
    assert h[:4]==b'FWA1'
    return read(struct.unpack('>Q',h[5:])[0])
def send(k,b):
    sys.stdout.buffer.write(b'FWA1'+k+struct.pack('>Q',len(b))+b)
    sys.stdout.buffer.flush()
h=json.loads(frame())
def control(kind,seq,payload):
    c={k:v for k,v in h.items() if k not in ('kind','sequence','payload')}
    c.update(kind=kind,sequence=seq,payload=payload)
    send(b'J',json.dumps(c,separators=(',',':')).encode())
control('ready',0,{})
src=frame()
inputs=json.loads(frame()) if h['payload']['analysis_inputs'] else None
assert sys.stdin.buffer.read()==b''
d=dict(version=1,kind='source_discovery',source_sha256=hashlib.sha256(src).hexdigest(),source_byte_length=len(src),assessment_only=True,effective_resolved=False,absolute_resolved=False,execution_admitted=False,declared_version=None,declared_build=None,completeness='unknown',contexts=[],tables=[],feature_counts=[],safe_issues=[])
if inputs:
    d.update(version=inputs['version'],kind='source_assessment',source_line_count=1,source_metadata={},selected_context=inputs['selected_context'],scope=inputs['scope'],inventory={},components=[],resources=[],issues=[],blocked=False)
    for k in ('declared_version','declared_build','completeness','contexts','tables','feature_counts','safe_issues'): d.pop(k)
    if d['version']==2: d['blocked_features']=[]
if MODE=='source': d['source_sha256']='0'*64
if MODE=='length': d['source_byte_length']+=1
if MODE=='version': d['version']=3
if MODE=='version_mismatch': d['version']=1
if MODE=='context': d['selected_context']={'kind':'vdom','vdom':'wrong'}
if MODE=='scope': d['scope']={}
if MODE=='flags': d['execution_admitted']=True
if MODE=='root_extra': d['extra']=True
# Deliberately noncanonical spaces are retained exactly by native publication.
body=b' \n'+json.dumps(d,separators=(', ', ': ')).encode()+b'\n'
digest=hashlib.sha256(body).hexdigest()
slot=h['payload']['output_slot']
payload=dict(artifact_id=slot['artifact_id'],format=slot['format'],sha256=digest,byte_length=len(body))
if MODE=='slot': payload['artifact_id']='wrong_slot'
if MODE=='role': payload['format']='source_assessment'
if MODE=='header_hash': payload['sha256']='0'*64
control('output',1,payload)
if MODE=='hold':
    while not os.path.exists(RELEASE): time.sleep(.005)
if MODE=='truncation':
    sys.stdout.buffer.write(b'FWA1B'+struct.pack('>Q',len(body))+body[:-1]); sys.stdout.buffer.flush(); raise SystemExit(0)
if MODE=='body_hash': body=body[:-1]+b'x'
send(b'B',body)
control('completed',2,dict(result_sha256='0'*64 if MODE=='completion' else digest))
if MODE=='trailing': sys.stdout.buffer.write(b'\n'); sys.stdout.buffer.flush()
if MODE=='signal': os.kill(os.getpid(),signal.SIGTERM)
raise SystemExit(7 if MODE=='nonzero' else 0)
"#;
    fn wait_publishing(f: &Fixture) -> bootstrap::Attempt {
        let end = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let rows = f.boot.incomplete("p", None).unwrap();
            if let Some(a) = rows.into_iter().find(|a| a.state == State::Publishing) {
                return a;
            }
            assert!(
                std::time::Instant::now() < end,
                "native admission was not observed"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    fn invalid_headers_bodies_and_terminal_transport_never_produce_a_result() {
        for mode in [
            "slot",
            "role",
            "header_hash",
            "source",
            "length",
            "version",
            "flags",
            "root_extra",
            "body_hash",
            "completion",
            "truncation",
            "trailing",
            "nonzero",
            "signal",
        ] {
            let f = Fixture::new();
            let peer = Peer::new(mode);
            let error = f
                .flow(peer.controller())
                .run(&start(), limits(), Arc::new(AtomicBool::new(false)))
                .unwrap_err();
            assert_eq!(error.stop, bootstrap_flow::StopOutcome::Recorded, "{mode}");
            let a = error.attempt.as_ref().unwrap();
            assert_eq!(a.state, State::Failed, "{mode}");
            assert!(a.result_artifact_id.is_none(), "{mode}");
            assert!(f
                .boot
                .cleanup_observation("p", &a.job_id, 1)
                .unwrap()
                .is_none());
            assert!(!format!("{error:?} {error}").contains("FLOW_CONFIG_SENTINEL"));
            if ["slot", "role"].contains(&mode) {
                assert_eq!(a.last_sequence, 0);
                assert!(f.meta.artifact("p", &a.output_artifact_id).is_err());
            } else {
                assert_eq!(a.last_sequence, 1);
                assert_eq!(
                    f.meta.artifact("p", &a.output_artifact_id).unwrap().state,
                    "reserved"
                );
            }
            f.assert_no_plaintext();
        }
    }
    #[test]
    fn protected_assessment_context_scope_and_version_cannot_be_worker_selected() {
        for mode in ["version_mismatch", "context", "scope"] {
            let f = Fixture::new();
            publish_inputs(&f, 2);
            let peer = Peer::new(mode);
            let e = f
                .flow(peer.controller())
                .run(&analyze_start(), limits(), Arc::new(AtomicBool::new(false)))
                .unwrap_err();
            assert_eq!(e.code, bootstrap_flow::Code::Body, "{mode}");
            let a = *e.attempt.unwrap();
            assert_eq!(a.state, State::Failed);
            assert_eq!(
                f.meta.artifact("p", &a.output_artifact_id).unwrap().state,
                "reserved"
            );
            f.assert_no_plaintext();
        }
    }
    #[test]
    fn exact_noncanonical_received_bytes_are_protected_and_read_back() {
        let f = Fixture::new();
        let peer = Peer::new("valid");
        let result = f
            .flow(peer.controller())
            .run(&start(), limits(), Arc::new(AtomicBool::new(false)))
            .unwrap();
        let b = f
            .service()
            .read("p", &result.artifact.artifact_id, &AtomicBool::new(false))
            .unwrap();
        assert!(b.starts_with(b" \n{"));
        assert!(b.ends_with(b"\n"));
        assert!(b
            .windows(b"\"kind\": \"source_discovery\"".len())
            .any(|w| w == b"\"kind\": \"source_discovery\""));
        use sha2::{Digest, Sha256};
        assert_eq!(hex::encode(Sha256::digest(&b)), result.artifact.sha256);
        assert_eq!(b.len() as u64, result.artifact.byte_length);
        assert_eq!(
            f.boot
                .output("p", &result.attempt.job_id, 1)
                .unwrap()
                .plaintext_sha256,
            result.artifact.sha256
        );
        f.assert_no_plaintext();
    }
    #[test]
    fn cancellation_after_admission_stops_only_owned_publishing_cas() {
        let f = Fixture::new();
        let peer = Peer::new("hold");
        let cancel = Arc::new(AtomicBool::new(false));
        let flow = f.flow(peer.controller());
        std::thread::scope(|s| {
            let c = cancel.clone();
            let handle = s.spawn(|| flow.run(&start(), limits(), c));
            let a = wait_publishing(&f);
            cancel.store(true, std::sync::atomic::Ordering::Release);
            peer.release();
            let e = handle.join().unwrap().unwrap_err();
            assert_eq!(e.code, bootstrap_flow::Code::Cancelled);
            assert_eq!(e.stop, bootstrap_flow::StopOutcome::Recorded);
            let stopped = f.boot.get("p", &a.job_id).unwrap();
            assert_eq!(stopped.state, State::Cancelled);
            assert_eq!(stopped.last_sequence, 1);
            assert_eq!(stopped.version, a.version + 1);
            assert_eq!(
                f.meta.artifact("p", &a.output_artifact_id).unwrap().state,
                "reserved"
            );
        });
        f.assert_no_plaintext();
    }
    #[test]
    fn stale_owned_attempt_failure_does_not_stop_external_new_retry() {
        let f = Fixture::new();
        let peer = Peer::new("hold");
        let cancel = Arc::new(AtomicBool::new(false));
        let flow = f.flow(peer.controller());
        std::thread::scope(|s| {
            let c = cancel.clone();
            let handle = s.spawn(|| flow.run(&start(), limits(), c));
            let a = wait_publishing(&f);
            let stopped = f.boot.stop(&a, State::Cancelled).unwrap();
            let retry = f.boot.retry(&stopped).unwrap();
            cancel.store(true, std::sync::atomic::Ordering::Release);
            peer.release();
            let e = handle.join().unwrap().unwrap_err();
            assert_eq!(e.stop, bootstrap_flow::StopOutcome::NotRecorded);
            assert_eq!(*e.attempt.unwrap(), a);
            assert_eq!(f.boot.get("p", &a.job_id).unwrap(), retry);
            assert_ne!(retry.output_artifact_id, a.output_artifact_id);
            assert!(f
                .boot
                .cleanup_observation("p", &a.job_id, 1)
                .unwrap()
                .is_none());
        });
        f.assert_no_plaintext();
    }
    #[test]
    fn locked_key_after_admission_retains_reservation_without_finishing() {
        let f = Fixture::new();
        let peer = Peer::new("hold");
        let flow = f.flow(peer.controller());
        std::thread::scope(|s| {
            let handle = s.spawn(|| flow.run(&start(), limits(), Arc::new(AtomicBool::new(false))));
            let a = wait_publishing(&f);
            f.vault.lock("fixture");
            peer.release();
            let e = handle.join().unwrap().unwrap_err();
            assert_eq!(e.code, bootstrap_flow::Code::Locked);
            assert_eq!(e.attempt.unwrap().state, State::Interrupted);
            assert_eq!(
                f.meta.artifact("p", &a.output_artifact_id).unwrap().state,
                "reserved"
            );
            assert!(f
                .boot
                .cleanup_observation("p", &a.job_id, 1)
                .unwrap()
                .is_none());
        });
        f.assert_no_plaintext();
    }
    #[test]
    fn disk_boundary_failure_is_interruption_not_manager_write_uncertainty() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new();
        let peer = Peer::new("hold");
        let flow = f.flow(peer.controller());
        std::thread::scope(|s| {
            let handle = s.spawn(|| flow.run(&start(), limits(), Arc::new(AtomicBool::new(false))));
            let a = wait_publishing(&f);
            // Owned anchored directory made unwritable; not a simulation of disk exhaustion.
            std::fs::set_permissions(
                f.root.path().join("protected"),
                std::fs::Permissions::from_mode(0o500),
            )
            .unwrap();
            peer.release();
            let e = handle.join().unwrap().unwrap_err();
            assert_eq!(e.code, bootstrap_flow::Code::Publication);
            assert_eq!(e.attempt.unwrap().state, State::Interrupted);
            assert_eq!(
                f.meta.artifact("p", &a.output_artifact_id).unwrap().state,
                "reserved"
            );
            std::fs::set_permissions(
                f.root.path().join("protected"),
                std::fs::Permissions::from_mode(0o700),
            )
            .unwrap();
        });
        f.assert_no_plaintext();
    }
    #[test]
    fn late_old_publication_cannot_finish_or_stop_new_retry() {
        let f = Fixture::new();
        let peer = Peer::new("hold");
        let flow = f.flow(peer.controller());
        std::thread::scope(|s| {
            let handle = s.spawn(|| flow.run(&start(), limits(), Arc::new(AtomicBool::new(false))));
            let a = wait_publishing(&f);
            let stopped = f.boot.stop(&a, State::Cancelled).unwrap();
            let retry = f.boot.retry(&stopped).unwrap();
            peer.release();
            let e = handle.join().unwrap().unwrap_err();
            assert_eq!(e.stop, bootstrap_flow::StopOutcome::NotRecorded);
            assert_eq!(*e.attempt.unwrap(), a);
            assert_eq!(f.boot.get("p", &a.job_id).unwrap(), retry);
            assert_eq!(
                f.meta.artifact("p", &a.output_artifact_id).unwrap().state,
                "finished"
            );
            assert!(f
                .boot
                .cleanup_observation("p", &a.job_id, 1)
                .unwrap()
                .is_none());
            assert!(f.meta.artifact("p", &retry.output_artifact_id).is_err());
        });
        f.assert_no_plaintext();
    }
    #[test]
    fn analyze_parent_advance_preserves_published_evidence_but_cannot_win_result() {
        let f = Fixture::new();
        publish_inputs(&f, 2);
        // A synthetic protected revision byte-container solely for native parent-CAS mutation.
        // It is never used as a semantically valid conversion or as execution approval.
        f.meta
            .reserve_owner("p", "revision", Owner::Revision)
            .unwrap();
        f.service()
            .publish(
                &Publication {
                    project_id: "p",
                    artifact_id: "revision_body",
                    owner_id: "revision",
                    owner_kind: Owner::Revision,
                    format: "conversion_revision",
                    format_version: 1,
                },
                b"{}",
                None,
                &AtomicBool::new(false),
            )
            .unwrap();
        let peer = Peer::new("hold");
        let flow = f.flow(peer.controller());
        std::thread::scope(|s| {
            let handle =
                s.spawn(|| flow.run(&analyze_start(), limits(), Arc::new(AtomicBool::new(false))));
            let a = wait_publishing(&f);
            f.meta
                .append_revision("p", "revision", "s", "revision_body", 0)
                .unwrap();
            peer.release();
            let e = handle.join().unwrap().unwrap_err();
            assert_eq!(e.code, bootstrap_flow::Code::Metadata);
            assert_eq!(e.attempt.unwrap().state, State::Interrupted);
            assert_eq!(f.meta.project("p").unwrap().revision_no, 1);
            assert_eq!(
                f.meta.artifact("p", &a.output_artifact_id).unwrap().state,
                "finished"
            );
            assert!(f
                .boot
                .cleanup_observation("p", &a.job_id, 1)
                .unwrap()
                .is_none());
        });
        f.assert_no_plaintext();
    }
    #[test]
    fn pending_delete_after_admission_prevents_result_without_erasing_binding() {
        let f = Fixture::new();
        let peer = Peer::new("hold");
        let flow = f.flow(peer.controller());
        std::thread::scope(|s| {
            let handle = s.spawn(|| flow.run(&start(), limits(), Arc::new(AtomicBool::new(false))));
            let a = wait_publishing(&f);
            f.meta.request_deletion("p").unwrap();
            peer.release();
            let e = handle.join().unwrap().unwrap_err();
            assert_eq!(e.attempt.unwrap().state, State::Interrupted);
            assert_eq!(
                f.meta.artifact("p", &a.output_artifact_id).unwrap().state,
                "reserved"
            );
            assert_eq!(f.boot.deletion_blockers("p").unwrap().output_bindings, 1);
        });
        f.assert_no_plaintext();
    }
    #[test]
    fn failed_observed_finish_retains_ciphertext_and_reopen_never_autofinishes() {
        let f = Fixture::new();
        f.db.lock().execute_batch("CREATE TRIGGER fixture_cleanup_failure BEFORE INSERT ON fw_migration_bootstrap_cleanup BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
        let peer = Peer::new("valid");
        let e = f
            .flow(peer.controller())
            .run(&start(), limits(), Arc::new(AtomicBool::new(false)))
            .unwrap_err();
        assert_eq!(e.code, bootstrap_flow::Code::Metadata);
        let a = *e.attempt.unwrap();
        assert_eq!(a.state, State::Interrupted);
        assert_eq!(
            f.meta.artifact("p", &a.output_artifact_id).unwrap().state,
            "finished"
        );
        let protected = f
            .service()
            .read("p", &a.output_artifact_id, &AtomicBool::new(false))
            .unwrap();
        assert!(!protected.is_empty());
        f.db.lock()
            .execute_batch("DROP TRIGGER fixture_cleanup_failure")
            .unwrap();
        let c = Connection::open(f.root.path().join("metadata.sqlite")).unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        let reopened = bootstrap::Store::new(Arc::new(Mutex::new(c))).unwrap();
        assert_eq!(reopened.get("p", &a.job_id).unwrap(), a);
        assert_eq!(reopened.incomplete("p", None).unwrap(), vec![a.clone()]);
        assert!(reopened
            .cleanup_observation("p", &a.job_id, 1)
            .unwrap()
            .is_none());
        assert_eq!(reopened.deletion_blockers("p").unwrap().output_bindings, 1);
        f.assert_no_plaintext();
    }
    #[test]
    fn cleanup_warning_is_durable_and_never_a_tree_gone_certificate() {
        let f = Fixture::new();
        let peer = Peer::new("valid");
        let result = f
            .flow(peer.controller())
            .run(&start(), limits(), Arc::new(AtomicBool::new(false)))
            .unwrap();
        #[cfg(target_os = "macos")]
        assert_eq!(
            result.cleanup.group_signal,
            bootstrap::GroupSignal::PermissionUnconfirmed
        );
        let c = Connection::open(f.root.path().join("metadata.sqlite")).unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        let reopened = bootstrap::Store::new(Arc::new(Mutex::new(c))).unwrap();
        assert_eq!(
            reopened
                .cleanup_observation("p", &result.attempt.job_id, 1)
                .unwrap(),
            Some(result.cleanup)
        );
        for group_signal in [
            bootstrap::GroupSignal::Delivered,
            bootstrap::GroupSignal::Absent,
            bootstrap::GroupSignal::PermissionUnconfirmed,
        ] {
            assert_eq!(
                bootstrap::CleanupObservation {
                    leader_reaped: true,
                    group_signal
                }
                .warning(),
                "FW_BOOTSTRAP_CLEANUP_UNCONFIRMED"
            );
        }
        f.assert_no_plaintext();
    }
    #[test]
    fn pre_cancel_and_locked_source_never_publish_or_disclose() {
        let f = Fixture::new();
        let peer = Peer::new("valid");
        let flow = f.flow(peer.controller());
        let e = flow
            .run(&start(), limits(), Arc::new(AtomicBool::new(true)))
            .unwrap_err();
        assert_eq!(e.code, bootstrap_flow::Code::Cancelled);
        assert_eq!(e.stop, bootstrap_flow::StopOutcome::NotStarted);
        assert!(f.boot.incomplete("p", None).unwrap().is_empty());
        f.vault.lock("fixture");
        let e = flow
            .run(&start(), limits(), Arc::new(AtomicBool::new(false)))
            .unwrap_err();
        assert_eq!(e.code, bootstrap_flow::Code::Locked);
        let a = *e.attempt.unwrap();
        assert_eq!(a.state, State::Interrupted);
        assert_eq!(a.last_sequence, 0);
        assert!(f.meta.artifact("p", &a.output_artifact_id).is_err());
        f.assert_no_plaintext();
    }
    fn analysis_inputs(version: u32) -> Vec<u8> {
        use sha2::{Digest, Sha256};
        let mut decisions = serde_json::json!({"ipv4_addresses":null,"ipv6_addresses":null,"protocol_services":null,"schedules":null});
        if version == 2 {
            decisions["networking"] = serde_json::Value::Null;
            decisions["policies"] = serde_json::Value::Null;
        }
        serde_json::to_vec(&serde_json::json!({"version":version,"kind":"analysis_inputs",
            "source_sha256":hex::encode(Sha256::digest(SOURCE)), "selected_context":{"kind":"vdom","vdom":"blue"},
            "scope":{"version":1,"kind":"scope","selected":["network_objects"],"approved_dependencies":[],
                "excluded":["service_objects","interfaces_zones","static_routes","access_policies","nat","identity","inspection"]},
            "component_decisions":decisions})).unwrap()
    }
    fn publish_inputs(f: &Fixture, version: u32) {
        f.service()
            .publish(
                &Publication {
                    project_id: "p",
                    artifact_id: "inputs",
                    owner_id: "s",
                    owner_kind: Owner::Snapshot,
                    format: "analysis_inputs",
                    format_version: 1,
                },
                &analysis_inputs(version),
                None,
                &AtomicBool::new(false),
            )
            .unwrap();
    }
    fn analyze_start() -> Start<'static> {
        Start {
            kind: Kind::Analyze,
            analysis_inputs_artifact_id: Some("inputs"),
            parent: Some(bootstrap::Parent {
                revision_id: None,
                revision_no: 0,
            }),
            ..start()
        }
    }
    #[test]
    fn actual_worker_analysis_v1_and_v2_use_protected_inputs_and_initial_parent_cas() {
        for version in [1, 2] {
            let f = Fixture::new();
            publish_inputs(&f, version);
            let result = f
                .flow(controller::Controller::new(runtime()).unwrap())
                .run(&analyze_start(), limits(), Arc::new(AtomicBool::new(false)))
                .unwrap();
            let bytes = f
                .service()
                .read("p", &result.artifact.artifact_id, &AtomicBool::new(false))
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["kind"], "source_assessment");
            assert_eq!(body["version"], version);
            assert_eq!(
                body["selected_context"],
                serde_json::json!({"kind":"vdom","vdom":"blue"})
            );
            assert_eq!(
                body["components"].as_array().unwrap().len(),
                if version == 1 { 4 } else { 6 }
            );
            assert_eq!(result.attempt.expected_revision_no, Some(0));
            assert_eq!(result.attempt.parent_revision_id, None);
            assert_eq!(
                f.meta
                    .artifact("p", &result.artifact.artifact_id)
                    .unwrap()
                    .format_version,
                1
            );
            assert_eq!(f.meta.project("p").unwrap().revision_no, 0);
            f.assert_no_plaintext();
        }
    }
    #[test]
    fn actual_worker_discovery_protects_and_finishes_without_revision() {
        let f = Fixture::new();
        let result = f
            .flow(controller::Controller::new(runtime()).unwrap())
            .run(&start(), limits(), Arc::new(AtomicBool::new(false)))
            .unwrap();
        assert_eq!(result.attempt.state, State::Finished);
        assert_eq!(result.attempt.last_sequence, 2);
        assert_eq!(
            result.artifact.artifact_id,
            result.attempt.output_artifact_id
        );
        assert_eq!(
            f.boot
                .cleanup_observation("p", &result.attempt.job_id, 1)
                .unwrap(),
            Some(result.cleanup)
        );
        assert_eq!(result.cleanup.warning(), "FW_BOOTSTRAP_CLEANUP_UNCONFIRMED");
        let bytes = f
            .service()
            .read("p", &result.artifact.artifact_id, &AtomicBool::new(false))
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["kind"], "source_discovery");
        assert_eq!(body["execution_admitted"], false);
        assert_eq!(f.meta.project("p").unwrap().revision_no, 0);
        f.assert_no_plaintext();
    }
}
