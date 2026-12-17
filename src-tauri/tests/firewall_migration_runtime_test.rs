//! Isolated synthetic native runtime checks; no app DB/keychain or IPC.
#![cfg(unix)]
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
#[expect(
    dead_code,
    reason = "This runtime harness borrows VaultLock without session consumers"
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
    expect(unused_imports, reason = "Runtime harness omits review transport")
)]
#[expect(
    dead_code,
    reason = "Runtime harness borrows controller without review transport"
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
#[cfg(test)]
mod tests {
    use super::*;
    use bootstrap::{Kind, Start, State};
    use parking_lot::Mutex;
    use runtime::{Cleanup, Error, JobIdentity, Runtime};
    use rusqlite::Connection;
    use sha2::Digest;
    use std::{
        path::PathBuf,
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc, Barrier,
        },
        time::{Duration, Instant},
    };
    use zeroize::Zeroizing;
    const SOURCE: &[u8] = b"config firewall address\n edit RUNTIME_SYNTHETIC_SENTINEL\n set subnet 192.0.2.1 255.255.255.255\n next\nend\n";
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
            startup: Duration::from_secs(10),
            overall: Duration::from_secs(20),
        }
    }
    fn python() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("sidecar/.venv/bin/python")
    }
    struct Fixture {
        root: tempfile::TempDir,
        db: Arc<Mutex<Connection>>,
        vault: Arc<vault::VaultLock>,
        boot: bootstrap::Store,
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
            meta.reserve_owner("p", "s", artifact_store::Owner::Snapshot)
                .unwrap();
            let vault = Arc::new(vault::VaultLock::new(Duration::from_secs(120)));
            vault.unlock("fixture", Zeroizing::new([7; 32]), "fixture".into());
            let f = Self {
                root,
                boot: bootstrap::Store::new(db.clone()).unwrap(),
                db,
                vault,
            };
            artifact_service::Service::new(meta.clone(), f.files(), f.vault.clone())
                .publish(
                    &artifact_service::Publication {
                        project_id: "p",
                        artifact_id: "source",
                        owner_kind: artifact_store::Owner::Snapshot,
                        owner_id: "s",
                        format: "source_text",
                        format_version: 1,
                    },
                    SOURCE,
                    None,
                    &AtomicBool::new(false),
                )
                .unwrap();
            meta.record_snapshot("p", "s", "source").unwrap();
            f
        }
        fn path(&self) -> PathBuf {
            self.root.path().join("metadata.sqlite")
        }
        fn files(&self) -> artifact_files::Store {
            artifact_files::Store::new(self.root.path().join("protected")).unwrap()
        }
        fn runtime(&self, lease: Arc<runtime_lease::Lease>) -> Arc<Runtime> {
            Arc::new(
                Runtime::new(
                    self.db.clone(),
                    self.files(),
                    self.vault.clone(),
                    controller::Controller::new(python()).unwrap(),
                    lease,
                )
                .unwrap(),
            )
        }
        fn fresh(&self) -> Arc<Runtime> {
            self.runtime(Arc::new(
                runtime_lease::Lease::acquire(&self.path()).unwrap(),
            ))
        }
        fn with_peer(&self, peer: &Peer) -> Arc<Runtime> {
            Arc::new(
                Runtime::new(
                    self.db.clone(),
                    self.files(),
                    self.vault.clone(),
                    controller::Controller::new(peer.executable.clone()).unwrap(),
                    Arc::new(runtime_lease::Lease::acquire(&self.path()).unwrap()),
                )
                .unwrap(),
            )
        }
        fn count(&self) -> u32 {
            self.db
                .lock()
                .query_row(
                    "SELECT count(*) FROM fw_migration_bootstrap_attempts",
                    [],
                    |r| r.get(0),
                )
                .unwrap()
        }
        fn no_plaintext(&self) {
            fn scan(path: &std::path::Path) {
                for entry in std::fs::read_dir(path).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        scan(&path);
                    } else {
                        let bytes = std::fs::read(path).unwrap();
                        assert!(!bytes
                            .windows(b"RUNTIME_SYNTHETIC_SENTINEL".len())
                            .any(|b| b == b"RUNTIME_SYNTHETIC_SENTINEL"));
                    }
                }
            }
            scan(self.root.path());
        }
    }
    fn gate(rt: &Runtime) -> (Arc<Barrier>, Arc<Barrier>) {
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        *rt.hooks.gate.lock() = Some((entered.clone(), release.clone()));
        (entered, release)
    }
    fn wait(rt: &Runtime, id: &JobIdentity) -> runtime::Status {
        let end = Instant::now() + Duration::from_secs(25);
        loop {
            let s = rt.status(id).unwrap();
            if !s.owned {
                return s;
            }
            assert!(Instant::now() < end, "owned task did not finish");
            std::thread::park_timeout(Duration::from_millis(5));
        }
    }
    struct Peer {
        _root: tempfile::TempDir,
        executable: PathBuf,
    }
    impl Peer {
        fn new() -> Self {
            use std::os::unix::fs::PermissionsExt;
            let root = tempfile::Builder::new()
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap();
            let executable = root.path().join("trusted-peer");
            // Static trusted test code, not source data or a caller-selected worker command.
            let script = format!(
                "#!{} -I\n{}",
                python().canonicalize().unwrap().display(),
                PEER
            );
            std::fs::write(&executable, script).unwrap();
            std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
            Self {
                _root: root,
                executable,
            }
        }
    }
    const PEER: &str = r#"
import sys, json, struct, hashlib, signal, time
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
h=json.loads(frame())
def control(kind,seq,payload):
    c={k:v for k,v in h.items() if k not in ('kind','sequence','payload')}
    c.update(kind=kind,sequence=seq,payload=payload)
    b=json.dumps(c,separators=(',',':')).encode()
    sys.stdout.buffer.write(b'FWA1J'+struct.pack('>Q',len(b))+b)
    sys.stdout.buffer.flush()
control('ready',0,{})
src=frame()
assert h['payload']['analysis_inputs'] is None
assert sys.stdin.buffer.read()==b''
slot=h['payload']['output_slot']
control('output',1,dict(artifact_id=slot['artifact_id'],format=slot['format'],sha256=hashlib.sha256(b'{}').hexdigest(),byte_length=2))
while True: time.sleep(.005)
"#;
    fn publishing(f: &Fixture, id: &JobIdentity) -> bootstrap::Attempt {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let a = f.boot.get("p", &id.job_id).unwrap();
            if a.state == State::Publishing {
                return a;
            }
            assert_eq!(a.state, State::Running);
            assert!(Instant::now() < end, "no admission");
            std::thread::park_timeout(Duration::from_millis(5));
        }
    }
    #[test]
    fn returns_persisted_identity_promptly_and_finishes_same_job() {
        let f = Fixture::new();
        let rt = f.fresh();
        let (entered, release) = gate(&rt);
        let before = Instant::now();
        let id = rt
            .start(&start(), limits())
            .expect("runtime must return the persisted identity");
        assert!(before.elapsed() < Duration::from_secs(2));
        entered.wait();
        assert_eq!(f.count(), 1);
        let persisted = f.boot.get("p", &id.job_id).unwrap();
        assert_eq!(
            (id.attempt, id.generation),
            (persisted.attempt, persisted.generation)
        );
        let s = rt.status(&id).unwrap();
        assert_eq!(s.state, State::Running);
        assert!(s.owned);
        assert_eq!(s.cleanup, Cleanup::MissingUnknown);
        assert_eq!(rt.start(&start(), limits()), Err(Error::Busy));
        assert_eq!(f.count(), 1);
        release.wait();
        let s = wait(&rt, &id);
        assert_eq!(s.state, State::Finished);
        assert!(s.result_artifact_id.is_some());
        assert!(matches!(s.cleanup, Cleanup::Observed(_)));
        assert_eq!(f.count(), 1);
        f.no_plaintext();
    }
    #[test]
    fn exact_cancel_before_source_io_is_requested_not_persisted_cancelled() {
        let f = Fixture::new();
        let rt = f.fresh();
        let (entered, release) = gate(&rt);
        f.vault.lock("fixture");
        let id = rt.start(&start(), limits()).unwrap();
        entered.wait();
        let mut wrong = id.clone();
        wrong.generation += 1;
        assert!(matches!(rt.status(&wrong), Err(Error::Stale)));
        assert_eq!(rt.cancel(&wrong), Err(Error::Stale));
        let mut wrong_attempt = id.clone();
        wrong_attempt.attempt += 1;
        assert_eq!(rt.cancel(&wrong_attempt), Err(Error::Stale));
        assert!(!rt.status(&id).unwrap().cancellation_requested);
        for _ in 0..2 {
            assert_eq!(rt.cancel(&id), Ok(runtime::Cancellation::Requested));
            let s = rt.status(&id).unwrap();
            assert!(s.cancellation_requested);
            assert_eq!(s.state, State::Running);
        }
        release.wait();
        let s = wait(&rt, &id);
        assert_eq!(s.state, State::Cancelled);
        assert_eq!(s.cleanup, Cleanup::MissingUnknown);
        assert_eq!(rt.cancel(&id), Err(Error::NotOwned));
        f.no_plaintext();
    }
    #[test]
    fn cancel_after_actual_admission_preserves_unknown_cleanup() {
        let f = Fixture::new();
        let peer = Peer::new();
        let rt = f.with_peer(&peer);
        let id = rt.start(&start(), limits()).unwrap();
        publishing(&f, &id);
        assert_eq!(rt.cancel(&id), Ok(runtime::Cancellation::Requested));
        let s = wait(&rt, &id);
        assert_eq!(s.state, State::Cancelled);
        assert_eq!(s.cleanup, Cleanup::MissingUnknown);
        assert_eq!(f.count(), 1);
        f.no_plaintext();
    }
    #[test]
    fn external_cancel_retry_and_late_old_completion_cannot_stop_retry() {
        let f = Fixture::new();
        let peer = Peer::new();
        let rt = f.with_peer(&peer);
        let id = rt.start(&start(), limits()).unwrap();
        let old = publishing(&f, &id);
        let stopped = f.boot.stop(&old, State::Cancelled).unwrap();
        let retry = f.boot.retry(&stopped).unwrap();
        assert!(matches!(rt.status(&id), Err(Error::Stale)));
        assert_eq!(rt.cancel(&id), Err(Error::Stale));
        let new_id = JobIdentity {
            project_id: retry.project_id.clone(),
            job_id: retry.job_id.clone(),
            attempt: retry.attempt,
            generation: retry.generation,
        };
        assert!(!rt.status(&new_id).unwrap().owned);
        assert_eq!(rt.cancel(&new_id), Err(Error::NotOwned));
        assert_eq!(rt.start(&start(), limits()), Err(Error::Busy));
        // Shutdown cancels the old exact task, never a persisted replacement's process.
        rt.shutdown().unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while rt.status(&new_id).unwrap().owned || rt.hooks.gate.lock().is_some() {
            assert!(Instant::now() < end);
            std::thread::yield_now();
        }
        // status for the retry is NotOwned even while old work exists; use the slot's capacity
        // through a closing runtime's reaping path, without inferring liveness from that status.
        loop {
            rt.shutdown().unwrap();
            if Arc::strong_count(&rt) == 1 {
                break;
            }
            assert!(Instant::now() < end);
            std::thread::park_timeout(Duration::from_millis(5));
        }
        rt.shutdown().unwrap();
        assert_eq!(f.boot.get("p", &id.job_id).unwrap(), retry);
        assert_eq!(f.count(), 2);
        f.no_plaintext();
    }
    #[test]
    fn reopening_leaves_running_and_publishing_rows_unowned_and_unknown() {
        let f = Fixture::new();
        let running = f.boot.start_bootstrap(&start()).unwrap();
        let a = f.boot.start_bootstrap(&start()).unwrap();
        let publishing = f
            .boot
            .admit_output(
                &a,
                &bootstrap::OutputClaim {
                    project_id: &a.project_id,
                    snapshot_id: &a.snapshot_id,
                    job_id: &a.job_id,
                    attempt: a.attempt,
                    generation: a.generation,
                    process_token: &a.process_token,
                    sequence: 1,
                    slot_id: &a.output_slot_id,
                    format: &a.output_format,
                    plaintext_bytes: 2,
                    plaintext_sha256: &hex::encode(sha2::Sha256::digest(b"{}")),
                },
            )
            .unwrap();
        f.vault.lock("fixture");
        for _ in 0..2 {
            let rt = f.fresh();
            for a in [&running, &publishing] {
                let id = JobIdentity {
                    project_id: a.project_id.clone(),
                    job_id: a.job_id.clone(),
                    attempt: a.attempt,
                    generation: a.generation,
                };
                let s = rt.status(&id).unwrap();
                assert_eq!(s.state, a.state);
                assert!(!s.owned);
                assert_eq!(s.cleanup, Cleanup::MissingUnknown);
                assert_eq!(rt.cancel(&id), Err(Error::NotOwned));
                assert_eq!(f.boot.get("p", &a.job_id).unwrap(), *a);
            }
            rt.shutdown().unwrap();
        }
        assert_eq!(f.count(), 2);
        f.no_plaintext();
    }
    #[test]
    fn spawn_failure_stops_only_new_attempt_and_capacity_is_reusable_without_source_io() {
        let f = Fixture::new();
        let rt = f.fresh();
        f.vault.lock("fixture");
        std::fs::remove_dir_all(f.root.path().join("protected")).unwrap();
        rt.hooks.fail_spawn.store(true, Ordering::Release);
        assert_eq!(rt.start(&start(), limits()), Err(Error::Spawn));
        let (job, state): (String, String) =
            f.db.lock()
                .query_row(
                    "SELECT job_id,state FROM fw_migration_bootstrap_attempts",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
        assert_eq!(state, "interrupted");
        let a = f.boot.get("p", &job).unwrap();
        assert!(f
            .boot
            .cleanup_observation("p", &job, a.attempt)
            .unwrap()
            .is_none());
        rt.hooks.fail_spawn.store(true, Ordering::Release);
        assert_eq!(rt.start(&start(), limits()), Err(Error::Spawn));
        assert_eq!(f.count(), 2);
        f.no_plaintext();
    }
    #[test]
    fn ended_panic_repairs_only_proven_owned_row_and_releases_capacity() {
        let f = Fixture::new();
        let rt = f.fresh();
        let (entered, release) = gate(&rt);
        f.vault.lock("fixture");
        rt.hooks.panic.store(true, Ordering::Release);
        let id = rt.start(&start(), limits()).unwrap();
        entered.wait();
        release.wait();
        let s = wait(&rt, &id);
        assert_eq!(s.state, State::Interrupted);
        assert_eq!(s.cleanup, Cleanup::MissingUnknown);
        rt.hooks.fail_spawn.store(true, Ordering::Release);
        assert_eq!(rt.start(&start(), limits()), Err(Error::Spawn));
        assert_eq!(f.count(), 2);
    }
    #[test]
    fn ended_old_panic_reaping_never_repairs_a_new_retry() {
        let f = Fixture::new();
        let rt = f.fresh();
        let (entered, release) = gate(&rt);
        f.vault.lock("fixture");
        rt.hooks.panic.store(true, Ordering::Release);
        let id = rt.start(&start(), limits()).unwrap();
        entered.wait();
        let old = f.boot.get("p", &id.job_id).unwrap();
        let stopped = f.boot.stop(&old, State::Cancelled).unwrap();
        let retry = f.boot.retry(&stopped).unwrap();
        release.wait();
        let end = Instant::now() + Duration::from_secs(5);
        let next = loop {
            match rt.start(&start(), limits()) {
                Ok(id) => break id,
                Err(Error::Busy) => {
                    assert!(Instant::now() < end);
                    std::thread::park_timeout(Duration::from_millis(5));
                }
                Err(code) => panic!("unexpected runtime code: {code}"),
            }
        };
        assert_eq!(wait(&rt, &next).state, State::Interrupted);
        assert_eq!(f.boot.get("p", &id.job_id).unwrap(), retry);
        assert_eq!(f.count(), 3);
    }
    #[test]
    fn fast_terminal_tasks_do_not_stick_busy_or_get_rewritten() {
        let f = Fixture::new();
        let rt = f.fresh();
        f.vault.lock("fixture");
        for _ in 0..8 {
            let id = rt.start(&start(), limits()).unwrap();
            assert_eq!(wait(&rt, &id).state, State::Interrupted);
            let terminal = f.boot.get("p", &id.job_id).unwrap();
            assert_eq!(rt.cancel(&id), Err(Error::NotOwned));
            rt.status(&id).unwrap();
            assert_eq!(f.boot.get("p", &id.job_id).unwrap(), terminal);
        }
        assert_eq!(f.count(), 8);
    }
    #[test]
    fn shutdown_requests_cancel_and_refuses_new_work_without_waiting() {
        let f = Fixture::new();
        let rt = f.fresh();
        let (entered, release) = gate(&rt);
        let id = rt.start(&start(), limits()).unwrap();
        entered.wait();
        let now = Instant::now();
        rt.shutdown().unwrap();
        assert!(now.elapsed() < Duration::from_secs(1));
        assert_eq!(rt.start(&start(), limits()), Err(Error::Closing));
        assert_eq!(f.count(), 1);
        assert!(rt.status(&id).unwrap().cancellation_requested);
        release.wait();
        assert_eq!(wait(&rt, &id).state, State::Cancelled);
        rt.shutdown().unwrap();
    }
    #[test]
    fn task_retains_lease_after_last_outer_arc_drops() {
        let f = Fixture::new();
        let lease = Arc::new(runtime_lease::Lease::acquire(&f.path()).unwrap());
        let rt = f.runtime(lease.clone());
        let (entered, release) = gate(&rt);
        f.vault.lock("fixture");
        let id = rt.start(&start(), limits()).unwrap();
        entered.wait();
        drop(rt);
        drop(lease);
        assert!(matches!(
            runtime_lease::Lease::acquire(&f.path()),
            Err(runtime_lease::LeaseError::Busy)
        ));
        release.wait();
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            match runtime_lease::Lease::acquire(&f.path()) {
                Ok(lease) => {
                    drop(lease);
                    break;
                }
                Err(runtime_lease::LeaseError::Busy) => {
                    assert!(Instant::now() < end);
                    std::thread::park_timeout(Duration::from_millis(5));
                }
                Err(e) => panic!("unexpected lease code: {e}"),
            }
        }
        assert_eq!(
            f.boot.get("p", &id.job_id).unwrap().state,
            State::Interrupted
        );
    }
    #[test]
    fn errors_are_fixed_source_free_native_codes() {
        for e in [
            Error::Busy,
            Error::Closing,
            Error::Stale,
            Error::NotOwned,
            Error::Missing,
            Error::Metadata,
            Error::Spawn,
            Error::StopUnrecorded,
            Error::Unsupported,
        ] {
            use std::error::Error;
            assert!(e.to_string().starts_with("FW_RUNTIME_"));
            assert!(e.source().is_none());
            assert!(!format!("{e:?}").contains("RUNTIME_SYNTHETIC_SENTINEL"));
        }
    }
}
