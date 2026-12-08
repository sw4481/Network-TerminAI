//! Native launch seam; synthetic encrypted fixtures only, no application runtime.
#![cfg(unix)]
#[path = "firewall_migration_bootstrap_flow_test.rs"]
mod existing;
pub use existing::*;

#[cfg(test)]
mod launch {
    use super::*;
    use bootstrap::{Kind, Start, State};
    use bootstrap_flow::{Code, SourceFlow, StopOutcome};
    use parking_lot::Mutex;
    use rusqlite::Connection;
    use std::{
        path::PathBuf,
        sync::{atomic::AtomicBool, Arc},
        time::Duration,
    };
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
    fn runtime() -> PathBuf {
        PathBuf::from(file!())
            .parent()
            .unwrap()
            .parent()
            .unwrap()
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
            let c = Connection::open_in_memory().unwrap();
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
            artifact_service::Service::new(meta.clone(), f.files(), f.vault.clone()).publish(
                &artifact_service::Publication { project_id: "p", artifact_id: "source", owner_kind: artifact_store::Owner::Snapshot, owner_id: "s", format: "source_text", format_version: 1 },
                b"config firewall address\n edit LAUNCH_SOURCE_SENTINEL\n set subnet 192.0.2.1 255.255.255.255\n next\nend\n", None, &AtomicBool::new(false)).unwrap();
            meta.record_snapshot("p", "s", "source").unwrap();
            f
        }
        fn files(&self) -> artifact_files::Store {
            artifact_files::Store::new(self.root.path().join("protected")).unwrap()
        }
        fn flow(&self) -> SourceFlow {
            SourceFlow::new(
                self.db.clone(),
                self.files(),
                self.vault.clone(),
                controller::Controller::new(runtime()).unwrap(),
            )
            .unwrap()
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
    fn ticket_has_no_clone_or_serde_authority() {
        // Ambiguous inference fails compilation if any forbidden impl is added.
        // These are API checks, not the behavioral RED proof.
        macro_rules! absent {
            ($bound:path) => {{
                trait Ambiguous<A> {
                    fn check() {}
                }
                impl<T: ?Sized> Ambiguous<()> for T {}
                struct Implemented;
                impl<T: ?Sized + $bound> Ambiguous<Implemented> for T {}
                let _ = <bootstrap_flow::StartedSource as Ambiguous<_>>::check;
            }};
        }
        absent!(Clone);
        absent!(serde::Serialize);
        absent!(serde::Deserialize<'static>);
    }
    #[test]
    fn persisted_identity_before_work_and_same_job_after_work() {
        let f = Fixture::new();
        let flow = f.flow();
        let ticket = flow.start_owned(&start()).unwrap();
        let a = ticket.attempt().clone();
        assert_eq!(f.count(), 1);
        assert_eq!(f.boot.get("p", &a.job_id).unwrap(), a);
        assert_eq!(a.state, State::Running);
        assert!(f
            .boot
            .cleanup_observation("p", &a.job_id, a.attempt)
            .unwrap()
            .is_none());
        let flow = Arc::new(flow);
        let worker = flow.clone();
        let result = std::thread::spawn(move || {
            worker.run_started(ticket, limits(), Arc::new(AtomicBool::new(false)))
        })
        .join()
        .unwrap()
        .unwrap();
        assert_eq!(result.attempt.job_id, a.job_id);
        assert_eq!(result.attempt.attempt, a.attempt);
        assert_eq!(result.attempt.generation, a.generation);
        assert_eq!(f.count(), 1);
        // Legacy entry point still creates and completes exactly one fresh job.
        let legacy = flow
            .run(&start(), limits(), Arc::new(AtomicBool::new(false)))
            .unwrap();
        assert_ne!(legacy.attempt.job_id, a.job_id);
        assert_eq!(f.count(), 2);
    }
    #[test]
    fn cancellation_before_execution_stops_only_owned_attempt_without_source_io() {
        let f = Fixture::new();
        let flow = f.flow();
        let ticket = flow.start_owned(&start()).unwrap();
        let a = ticket.attempt().clone();
        f.vault.lock("fixture");
        let e = flow
            .run_started(ticket, limits(), Arc::new(AtomicBool::new(true)))
            .unwrap_err();
        assert_eq!(e.code, Code::Cancelled);
        assert_eq!(e.stop, StopOutcome::Recorded);
        assert_eq!(f.boot.get("p", &a.job_id).unwrap().state, State::Cancelled);
        assert!(f
            .boot
            .cleanup_observation("p", &a.job_id, a.attempt)
            .unwrap()
            .is_none());
    }
    #[test]
    fn cancelled_and_retried_tickets_never_stop_a_new_owner() {
        for retry in [false, true] {
            let f = Fixture::new();
            let flow = f.flow();
            let ticket = flow.start_owned(&start()).unwrap();
            let a = ticket.attempt().clone();
            let stopped = f.boot.stop(&a, State::Cancelled).unwrap();
            let expected = if retry {
                f.boot.retry(&stopped).unwrap()
            } else {
                stopped
            };
            f.vault.lock("fixture");
            let e = flow
                .run_started(ticket, limits(), Arc::new(AtomicBool::new(false)))
                .unwrap_err();
            assert_eq!(e.code, Code::Metadata);
            assert_eq!(e.stop, StopOutcome::NotRecorded);
            assert_eq!(*e.attempt.unwrap(), a);
            assert_eq!(f.boot.get("p", &a.job_id).unwrap(), expected);
            assert!(f
                .boot
                .cleanup_observation("p", &a.job_id, a.attempt)
                .unwrap()
                .is_none());
        }
    }
    #[test]
    fn changed_persisted_cas_is_rejected_before_source_io() {
        let f = Fixture::new();
        let flow = f.flow();
        let ticket = flow.start_owned(&start()).unwrap();
        let a = ticket.attempt().clone();
        let actual = f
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
                    plaintext_sha256: &"0".repeat(64),
                },
            )
            .unwrap();
        f.vault.lock("fixture");
        let e = flow
            .run_started(ticket, limits(), Arc::new(AtomicBool::new(false)))
            .unwrap_err();
        assert_eq!(e.code, Code::Metadata);
        assert_eq!(e.stop, StopOutcome::NotRecorded);
        assert_eq!(*e.attempt.unwrap(), a);
        assert_eq!(f.boot.get("p", &a.job_id).unwrap(), actual);
    }
    #[test]
    fn foreign_flow_rejected_even_with_same_database_without_disclosure() {
        let f = Fixture::new();
        let flow = f.flow();
        let foreign = f.flow();
        let ticket = flow.start_owned(&start()).unwrap();
        let a = ticket.attempt().clone();
        let e = foreign
            .run_started(ticket, limits(), Arc::new(AtomicBool::new(false)))
            .unwrap_err();
        assert_eq!(e.code, Code::Binding);
        assert_eq!(e.stop, StopOutcome::NotStarted);
        assert!(e.attempt.is_none());
        assert_eq!(f.boot.get("p", &a.job_id).unwrap(), a);
    }
    #[test]
    fn dropped_ticket_is_only_observational_and_start_does_not_read_source() {
        let f = Fixture::new();
        let flow = f.flow();
        f.vault.lock("fixture");
        std::fs::remove_dir_all(f.root.path().join("protected")).unwrap();
        let ticket = flow.start_owned(&start()).unwrap();
        let a = ticket.attempt().clone();
        drop(ticket);
        assert_eq!(f.boot.get("p", &a.job_id).unwrap(), a);
        assert!(f
            .boot
            .cleanup_observation("p", &a.job_id, a.attempt)
            .unwrap()
            .is_none());
        assert_eq!(f.count(), 1);
    }
}
