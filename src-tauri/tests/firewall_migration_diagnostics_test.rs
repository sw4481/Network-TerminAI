//! Synthetic owned worker failure through the real flow and runtime status; no app profile.
#![cfg(unix)]
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
#[expect(
    dead_code,
    reason = "This diagnostic harness borrows VaultLock without session consumers"
)]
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
    expect(unused_imports, reason = "Diagnostic harness omits review transport")
)]
#[expect(
    dead_code,
    reason = "Diagnostic harness borrows controller without review transport"
)]
#[path = "../src/firewall_migration/controller.rs"]
pub mod controller;
#[path = "../src/firewall_migration/runtime.rs"]
pub mod runtime;
#[path = "../src/firewall_migration/runtime_lease.rs"]
pub mod runtime_lease;
pub mod firewall_migration {
    pub use crate::{
        analysis_body, analysis_protocol, artifact, artifact_files as files,
        artifact_service as service, artifact_store as store, bootstrap, bootstrap_flow,
        controller, runtime, runtime_lease,
    };
}
use bootstrap::{Kind, Start, State};
use parking_lot::Mutex;
use rusqlite::Connection;
use std::{
    sync::{atomic::AtomicBool, Arc},
    time::{Duration, Instant},
};
struct Fixture {
    root: tempfile::TempDir,
    db: Arc<Mutex<Connection>>,
    vault: Arc<vault::VaultLock>,
}
impl Fixture {
    fn new() -> Self {
        Self::with_migration(true)
    }
    fn with_migration(diagnostics: bool) -> Self {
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
        ] {
            c.execute_batch(sql).unwrap();
        }
        if diagnostics {
            c.execute_batch(include_str!(
                "../migrations/V0113__firewall_migration_diagnostics.sql"
            ))
            .unwrap();
        }
        c.execute("INSERT INTO vault_envelopes(id,name,kdf_params_json,salt_blob) VALUES ('fixture','fixture','{}',?1)", [vec![0u8;16]]).unwrap();
        let db = Arc::new(Mutex::new(c));
        let meta = artifact_store::Store::new(db.clone()).unwrap();
        meta.create_project("p", "fixture", 1).unwrap();
        meta.reserve_owner("p", "s", artifact_store::Owner::Snapshot)
            .unwrap();
        let vault = Arc::new(vault::VaultLock::new(Duration::from_secs(120)));
        vault.unlock(
            "fixture",
            zeroize::Zeroizing::new([7; 32]),
            "fixture".into(),
        );
        let f = Self { root, db, vault };
        artifact_service::Service::new(meta.clone(), f.files(), f.vault.clone()).publish(
            &artifact_service::Publication {project_id:"p",artifact_id:"source",owner_kind:artifact_store::Owner::Snapshot,owner_id:"s",format:"source_text",format_version:1},
            b"config firewall address\n edit SYNTHETIC_DIAGNOSTIC\n set subnet 192.0.2.1 255.255.255.255\n next\nend\n", None, &AtomicBool::new(false)).unwrap();
        meta.record_snapshot("p", "s", "source").unwrap();
        f
    }
    fn files(&self) -> artifact_files::Store {
        artifact_files::Store::new(self.root.path().join("protected")).unwrap()
    }
    fn boot(&self) -> bootstrap::Store {
        bootstrap::Store::new(self.db.clone()).unwrap()
    }
    fn runtime(&self) -> Arc<runtime::Runtime> {
        self.runtime_with("analysis_failed", self.db.clone())
    }
    fn runtime_with(&self, code: &str, db: Arc<Mutex<Connection>>) -> Arc<runtime::Runtime> {
        use std::os::unix::fs::PermissionsExt;
        let executable = self.root.path().join("trusted-peer");
        let python = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("sidecar/.venv/bin/python")
            .canonicalize()
            .unwrap();
        let script = format!(
            "#!{} -I\n{}",
            python.display(),
            PEER.replace("analysis_failed", code)
        );
        std::fs::write(&executable, script).unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        Arc::new(
            runtime::Runtime::new(
                db,
                self.files(),
                self.vault.clone(),
                controller::Controller::new(executable).unwrap(),
                Arc::new(
                    runtime_lease::Lease::acquire(&self.root.path().join("metadata.sqlite"))
                        .unwrap(),
                ),
            )
            .unwrap(),
        )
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
fn limits() -> controller::Timeouts {
    controller::Timeouts {
        startup: Duration::from_secs(5),
        overall: Duration::from_secs(10),
    }
}
fn wait(rt: &runtime::Runtime, id: &runtime::JobIdentity) -> runtime::Status {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        let s = rt.status(id).unwrap();
        if !s.owned {
            return s;
        }
        assert!(Instant::now() < end);
        std::thread::park_timeout(Duration::from_millis(5));
    }
}
const PEER: &str = r#"
import sys,json,struct,signal
signal.alarm(15)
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
h=json.loads(frame())
def control(kind,seq,payload):
    c={k:v for k,v in h.items() if k not in ('kind','sequence','payload')}
    c.update(kind=kind,sequence=seq,payload=payload)
    b=json.dumps(c,separators=(',',':')).encode()
    sys.stdout.buffer.write(b'FWA1J'+struct.pack('>Q',len(b))+b)
    sys.stdout.buffer.flush()
control('ready',0,{})
frame()
assert sys.stdin.buffer.read()==b''
control('error',1,{'code':'analysis_failed'})
sys.exit(1)
"#;
#[test]
fn worker_failure_reason_survives_real_flow_and_status() {
    let f = Fixture::new();
    let rt = f.runtime();
    let id = rt.start(&start(), limits()).unwrap();
    let s = wait(&rt, &id);
    assert_eq!(s.state, State::Failed);
    assert!(
        format!("{s:?}").contains("FW_DIAG_WORKER_ANALYSIS_FAILED"),
        "fixed worker reason missing from status: {s:?}"
    );
    assert_eq!(
        s.diagnostic,
        Some(diagnostic(
            bootstrap::DiagnosticCode::WorkerAnalysisFailed,
            bootstrap::DiagnosticStage::Worker
        ))
    );
    assert!(s.result_artifact_id.is_none());
    drop(rt);
    let reopened = Arc::new(Mutex::new(
        Connection::open(f.root.path().join("metadata.sqlite")).unwrap(),
    ));
    let rt = f.runtime_with("analysis_failed", reopened);
    let persisted = rt.status(&id).unwrap();
    assert_eq!(persisted.state, s.state);
    assert_eq!(persisted.diagnostic, s.diagnostic);
    assert!(!persisted.owned);
}
fn diagnostic(
    code: bootstrap::DiagnosticCode,
    stage: bootstrap::DiagnosticStage,
) -> bootstrap::Diagnostic {
    bootstrap::Diagnostic { code, stage }
}
fn identity(a: &bootstrap::Attempt) -> runtime::JobIdentity {
    runtime::JobIdentity {
        project_id: a.project_id.clone(),
        job_id: a.job_id.clone(),
        attempt: a.attempt,
        generation: a.generation,
    }
}
#[test]
fn all_seven_worker_codes_remain_distinct_through_actual_protocol() {
    use bootstrap::DiagnosticCode as D;
    for (wire, code) in [
        ("invalid_protocol", D::WorkerInvalidProtocol),
        ("source_hash_mismatch", D::WorkerSourceHashMismatch),
        ("inputs_hash_mismatch", D::WorkerInputsHashMismatch),
        ("invalid_source", D::WorkerInvalidSource),
        ("invalid_analysis_inputs", D::WorkerInvalidAnalysisInputs),
        ("analysis_failed", D::WorkerAnalysisFailed),
        ("output_limit", D::WorkerOutputLimit),
    ] {
        let f = Fixture::new();
        let rt = f.runtime_with(wire, f.db.clone());
        let id = rt.start(&start(), limits()).unwrap();
        let s = wait(&rt, &id);
        assert_eq!(s.state, State::Failed);
        assert_eq!(
            s.diagnostic,
            Some(diagnostic(code, bootstrap::DiagnosticStage::Worker))
        );
    }
}
#[test]
fn migration_preserves_historical_failed_row_without_inventing_reason() {
    let f = Fixture::with_migration(false);
    f.db.lock().execute_batch("INSERT INTO fw_migration_bootstrap_attempts(project_id,job_id,attempt,generation,process_token,kind,snapshot_id,source_artifact_id,source_sha256,source_bytes,output_slot_id,output_artifact_id,output_format) SELECT 'p','historical',1,1,'historical_token','discover','s','source',plaintext_sha256,plaintext_bytes,'historical_slot','historical_output','source_inventory' FROM fw_migration_artifacts WHERE id='source'; UPDATE fw_migration_bootstrap_attempts SET state='failed',state_version=1 WHERE job_id='historical';").unwrap();
    // Missing production migration is not silently tolerated by the repository.
    assert_eq!(
        f.boot().get("p", "historical"),
        Err(bootstrap::Error::Metadata)
    );
    f.db.lock()
        .execute_batch(include_str!(
            "../migrations/V0113__firewall_migration_diagnostics.sql"
        ))
        .unwrap();
    let a = f.boot().get("p", "historical").unwrap();
    let s = f.runtime().status(&identity(&a)).unwrap();
    assert_eq!(s.state, State::Failed);
    assert!(s.diagnostic.is_none());
}
#[test]
fn stale_identity_and_retry_neither_corrupt_nor_inherit_diagnostic() {
    use bootstrap::{DiagnosticCode as D, DiagnosticStage as S};
    let f = Fixture::new();
    let boot = f.boot();
    let a = boot.start_bootstrap(&start()).unwrap();
    let d = diagnostic(D::Timeout, S::Worker);
    let stopped = boot
        .stop_with_diagnostic(&a, State::Interrupted, Some(d))
        .unwrap();
    let retry = boot.retry(&stopped).unwrap();
    assert!(retry.diagnostic.is_none());
    assert!(boot
        .stop_with_diagnostic(&a, State::Failed, Some(diagnostic(D::Binding, S::Source)))
        .is_err());
    assert!(boot
        .stop_with_diagnostic(&stopped, State::Failed, Some(d))
        .is_err());
    assert_eq!(boot.get("p", &a.job_id).unwrap(), retry);
    let rt = f.runtime();
    assert!(matches!(
        rt.status(&identity(&stopped)),
        Err(runtime::Error::Stale)
    ));
    let mut forged = retry.clone();
    forged.process_token = "forged".into();
    assert!(boot
        .stop_with_diagnostic(&forged, State::Failed, Some(d))
        .is_err());
    assert!(rt.status(&identity(&retry)).unwrap().diagnostic.is_none());
    let prior:(String,String)=f.db.lock().query_row("SELECT diagnostic_code,diagnostic_stage FROM fw_migration_bootstrap_attempts WHERE job_id=?1 AND attempt=1",[&a.job_id],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
    assert_eq!(prior, ("FW_DIAG_TIMEOUT".into(), "worker".into()));
}
#[test]
fn terminal_cas_diagnostic_rolls_back_and_terminal_rows_cannot_be_edited() {
    use bootstrap::{DiagnosticCode as D, DiagnosticStage as S};
    let f = Fixture::new();
    let boot = f.boot();
    let a = boot.start_bootstrap(&start()).unwrap();
    let d = diagnostic(D::Publication, S::Publication);
    f.db.lock().execute_batch("CREATE TEMP TRIGGER reject_stop AFTER UPDATE ON fw_migration_bootstrap_attempts WHEN NEW.state='failed' BEGIN SELECT RAISE(ABORT,'FIXED_TEST_FAILURE'); END;").unwrap();
    assert!(boot
        .stop_with_diagnostic(&a, State::Failed, Some(d))
        .is_err());
    assert_eq!(boot.get("p", &a.job_id).unwrap(), a);
    f.db.lock()
        .execute_batch("DROP TRIGGER reject_stop")
        .unwrap();
    let stopped = boot
        .stop_with_diagnostic(&a, State::Failed, Some(d))
        .unwrap();
    assert_eq!(stopped.diagnostic, Some(d));
    assert!(f.db.lock().execute("UPDATE fw_migration_bootstrap_attempts SET diagnostic_code='FW_DIAG_TIMEOUT',state_version=state_version+1 WHERE job_id=?1",[&a.job_id]).is_err());
    assert_eq!(boot.get("p", &a.job_id).unwrap(), stopped);
}
#[test]
fn stop_storage_failure_never_claims_a_recorded_worker_reason() {
    let f = Fixture::new();
    let rt = f.runtime();
    f.db.lock().execute_batch("CREATE TEMP TRIGGER reject_stop AFTER UPDATE ON fw_migration_bootstrap_attempts WHEN NEW.state IN ('failed','interrupted') BEGIN SELECT RAISE(ABORT,'FIXED_TEST_FAILURE'); END;").unwrap();
    let id = rt.start(&start(), limits()).unwrap();
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        match rt.status(&id) {
            Err(runtime::Error::StopUnrecorded) => break,
            Ok(s) => {
                assert_eq!(s.state, State::Running);
                assert!(s.diagnostic.is_none());
                assert!(Instant::now() < end);
                std::thread::park_timeout(Duration::from_millis(5));
            }
            other => panic!("unexpected fixed status: {other:?}"),
        }
    }
    let a = f.boot().get("p", &id.job_id).unwrap();
    assert_eq!(a.state, State::Running);
    assert!(a.diagnostic.is_none());
    f.db.lock()
        .execute_batch("DROP TRIGGER reject_stop")
        .unwrap();
    let s = rt.status(&id).unwrap();
    assert_eq!(s.state, State::Interrupted);
    assert_eq!(
        s.diagnostic,
        Some(diagnostic(
            bootstrap::DiagnosticCode::Repair,
            bootstrap::DiagnosticStage::Runtime
        ))
    );
}
#[test]
fn runtime_spawn_and_source_lock_report_actual_stage_not_terminal_inference() {
    use bootstrap::{DiagnosticCode as D, DiagnosticStage as S};
    let f = Fixture::new();
    let rt = f.runtime();
    rt.hooks
        .fail_spawn
        .store(true, std::sync::atomic::Ordering::Release);
    assert_eq!(rt.start(&start(), limits()), Err(runtime::Error::Spawn));
    let job: String =
        f.db.lock()
            .query_row(
                "SELECT job_id FROM fw_migration_bootstrap_attempts",
                [],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(
        f.boot().get("p", &job).unwrap().diagnostic,
        Some(diagnostic(D::Spawn, S::Runtime))
    );
    f.vault.lock("fixture");
    let id = rt.start(&start(), limits()).unwrap();
    let s = wait(&rt, &id);
    assert_eq!(s.state, State::Interrupted);
    assert_eq!(s.diagnostic, Some(diagnostic(D::Locked, S::Source)));
}
#[test]
fn database_rejects_nonfixed_diagnostic_and_incomplete_pair() {
    let f = Fixture::new();
    let a = f.boot().start_bootstrap(&start()).unwrap();
    for (code, stage) in [
        (Some("RAW_SOURCE_MUST_NOT_BE_STORED"), Some("worker")),
        (Some("FW_DIAG_TIMEOUT"), None),
        (None, Some("worker")),
        (Some("FW_DIAG_TIMEOUT"), Some("arbitrary")),
    ] {
        assert!(f.db.lock().execute("UPDATE fw_migration_bootstrap_attempts SET state='failed',state_version=state_version+1,diagnostic_code=?1,diagnostic_stage=?2 WHERE job_id=?3",rusqlite::params![code,stage,a.job_id]).is_err());
        assert_eq!(f.boot().get("p", &a.job_id).unwrap(), a);
    }
}
