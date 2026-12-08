//! Synthetic repair regressions; reuse the unchanged native module wiring and cases.
#![cfg(unix)]
#[path = "firewall_migration_runtime_test.rs"]
mod harness;
pub use harness::*;

use bootstrap::{Kind, Start, State};
use parking_lot::Mutex;
use runtime::{Error, Runtime};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Barrier,
};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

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
struct Fixture {
    _root: tempfile::TempDir,
    db: Arc<Mutex<rusqlite::Connection>>,
    boot: bootstrap::Store,
    rt: Arc<Runtime>,
}
impl Fixture {
    fn new() -> Self {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let path = root.path().join("metadata.sqlite");
        let c = rusqlite::Connection::open(&path).unwrap();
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
        let files = artifact_files::Store::new(root.path().join("protected")).unwrap();
        artifact_service::Service::new(
            meta.clone(),
            artifact_files::Store::new(root.path().join("protected")).unwrap(),
            vault.clone(),
        )
        .publish(
            &artifact_service::Publication {
                project_id: "p",
                artifact_id: "source",
                owner_kind: artifact_store::Owner::Snapshot,
                owner_id: "s",
                format: "source_text",
                format_version: 1,
            },
            b"config firewall address\nend\n",
            None,
            &AtomicBool::new(false),
        )
        .unwrap();
        meta.record_snapshot("p", "s", "source").unwrap();
        // All test workers panic before any source or interpreter I/O.
        vault.lock("fixture");
        let rt = Arc::new(
            Runtime::new(
                db.clone(),
                files,
                vault,
                controller::Controller::new("/usr/bin/false".into()).unwrap(),
                Arc::new(runtime_lease::Lease::acquire(&path).unwrap()),
            )
            .unwrap(),
        );
        Self {
            boot: bootstrap::Store::new(db.clone()).unwrap(),
            db,
            rt,
            _root: root,
        }
    }
    fn ended_panic(&self) -> runtime::JobIdentity {
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        *self.rt.hooks.gate.lock() = Some((entered.clone(), release.clone()));
        self.rt.hooks.panic.store(true, Ordering::Release);
        let id = self.rt.start(&start(), limits()).unwrap();
        entered.wait();
        release.wait();
        // The work closure's last Runtime Arc drops during unwind before the handle finishes.
        let end = Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(&self.rt) != 1 {
            assert!(Instant::now() < end);
            std::thread::yield_now();
        }
        id
    }
    fn stop_fault(&self) {
        self.db.lock().execute_batch("CREATE TRIGGER fail_repair BEFORE UPDATE OF state ON fw_migration_bootstrap_attempts WHEN NEW.state='interrupted' BEGIN SELECT RAISE(ABORT,'synthetic stop failure'); END;").unwrap();
    }
    fn repair_error(&self, id: &runtime::JobIdentity) {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            match self.rt.status(id) {
                Err(Error::StopUnrecorded) => return,
                Ok(s) => assert!(s.owned),
                Err(e) => panic!("unexpected repair error: {e}"),
            }
            assert!(Instant::now() < end);
            std::thread::yield_now();
        }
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
}

#[test]
fn failed_stop_retains_exact_attempt_and_capacity_until_explicit_retry() {
    let f = Fixture::new();
    f.stop_fault();
    let id = f.ended_panic();
    f.repair_error(&id);
    let original = f.boot.get("p", &id.job_id).unwrap();
    assert_eq!(original.state, State::Running);
    // Persistent fault must keep retrying the SAME repair, not admit a new job.
    assert_eq!(f.rt.start(&start(), limits()), Err(Error::StopUnrecorded));
    assert_eq!(f.count(), 1);
    assert_eq!(f.boot.get("p", &id.job_id).unwrap(), original);
    f.db.lock()
        .execute_batch("DROP TRIGGER fail_repair")
        .unwrap();
    let status = f.rt.status(&id).unwrap();
    assert_eq!(status.state, State::Interrupted);
    assert!(!status.owned);
    let repaired = f.boot.get("p", &id.job_id).unwrap();
    assert_eq!(repaired.attempt, original.attempt);
    assert_eq!(repaired.process_token, original.process_token);
    assert_eq!(repaired.version, original.version + 1);
    f.rt.hooks.fail_spawn.store(true, Ordering::Release);
    assert_eq!(f.rt.start(&start(), limits()), Err(Error::Spawn));
    assert_eq!(f.count(), 2);
}

#[test]
fn retained_failed_repair_does_not_stop_replacement_retry() {
    let f = Fixture::new();
    f.stop_fault();
    let id = f.ended_panic();
    f.repair_error(&id);
    let original = f.boot.get("p", &id.job_id).unwrap();
    let stopped = f.boot.stop(&original, State::Cancelled).unwrap();
    let retry = f.boot.retry(&stopped).unwrap();
    assert!(matches!(f.rt.status(&id), Err(Error::Stale)));
    assert_eq!(f.rt.cancel(&id), Err(Error::Stale));
    // Still-failing stop trigger proves reaping doesn't attempt to stop the retry.
    f.rt.shutdown().unwrap();
    assert_eq!(f.boot.get("p", &id.job_id).unwrap(), retry);
    assert_eq!(f.count(), 2);
}
