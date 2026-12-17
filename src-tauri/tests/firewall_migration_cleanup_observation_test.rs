//! Synthetic metadata facts only: no process/body validation or cleanup authority.
#![cfg(unix)]
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
#[expect(
    dead_code,
    reason = "This metadata harness borrows VaultLock without session consumers"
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
pub mod firewall_migration {
    pub use crate::{
        artifact, artifact_files as files, artifact_service as service, artifact_store as store,
        bootstrap,
    };
}

#[cfg(test)]
mod tests {
    use super::{
        artifact_files,
        artifact_service::{Publication, Service},
        artifact_store::{self, ArtifactSpec, Owner},
        bootstrap::*,
        vault::VaultLock,
    };
    use parking_lot::Mutex;
    use rusqlite::{params, Connection};
    use sha2::{Digest, Sha256};
    use std::sync::Arc;
    const SOURCE: &[u8] = b"synthetic source";
    const BODY: &[u8] = b"synthetic read-only result; not a validated assessment schema";
    fn hash(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }
    fn observation(signal: GroupSignal) -> CleanupObservation {
        CleanupObservation {
            leader_reaped: true,
            group_signal: signal,
        }
    }
    struct Fixture {
        db: Arc<Mutex<Connection>>,
        meta: artifact_store::Store,
        boot: Store,
        temp: tempfile::TempDir,
    }
    impl Fixture {
        fn new(migrated: bool) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let temp = tempfile::Builder::new()
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap();
            let conn = Connection::open(temp.path().join("synthetic.sqlite")).unwrap();
            conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
            for sql in [
                include_str!("../migrations/V0041__vault_and_recordings.sql"),
                include_str!("../migrations/V0110__firewall_migration.sql"),
                include_str!("../migrations/V0111__firewall_migration_bootstrap.sql"),
            ] {
                conn.execute_batch(sql).unwrap();
            }
            if migrated {
                conn.execute_batch(include_str!(
                    "../migrations/V0112__firewall_migration_cleanup.sql"
                ))
                .unwrap();
            }
            conn.execute_batch(include_str!(
                "../migrations/V0113__firewall_migration_diagnostics.sql"
            ))
            .unwrap();
            conn.execute("INSERT INTO vault_envelopes(id,name,kdf_params_json,salt_blob) VALUES ('synthetic','synthetic','{}',?1)", [vec![0u8;16]]).unwrap();
            let db = Arc::new(Mutex::new(conn));
            let meta = artifact_store::Store::new(db.clone()).unwrap();
            meta.create_project("p", "synthetic", 1).unwrap();
            meta.reserve_owner("p", "s", Owner::Snapshot).unwrap();
            meta.reserve_artifact(&ArtifactSpec {
                project_id: "p",
                id: "source",
                owner_id: "s",
                owner_kind: Owner::Snapshot,
                format: "source_text",
                format_version: 1,
                envelope_id: "synthetic",
                key_version: 1,
                plaintext_bytes: SOURCE.len() as u64,
                plaintext_sha256: &hash(SOURCE),
            })
            .unwrap();
            let boot = Store::new(db.clone()).unwrap();
            let f = Self {
                db,
                meta,
                boot,
                temp,
            };
            f.publish("source", "source_text", SOURCE);
            f.meta.record_snapshot("p", "s", "source").unwrap();
            f
        }
        fn publish(&self, id: &str, format: &str, body: &[u8]) {
            use std::{sync::atomic::AtomicBool, time::Duration};
            use zeroize::Zeroizing;
            let lock = Arc::new(VaultLock::new(Duration::from_secs(60)));
            lock.unlock("synthetic", Zeroizing::new([7; 32]), "synthetic".into());
            let service = Service::new(
                self.meta.clone(),
                artifact_files::Store::new(self.temp.path().join("artifacts")).unwrap(),
                lock,
            );
            let cancel = AtomicBool::new(false);
            service
                .publish(
                    &Publication {
                        project_id: "p",
                        artifact_id: id,
                        owner_id: "s",
                        owner_kind: Owner::Snapshot,
                        format,
                        format_version: 1,
                    },
                    body,
                    None,
                    &cancel,
                )
                .unwrap();
            assert_eq!(service.read("p", id, &cancel).unwrap().as_slice(), body);
        }
        fn publishing(&self) -> Attempt {
            self.publishing_kind(Kind::Discover)
        }
        fn publishing_kind(&self, kind: Kind) -> Attempt {
            if kind == Kind::Analyze {
                self.meta
                    .reserve_artifact(&ArtifactSpec {
                        project_id: "p",
                        id: "inputs",
                        owner_id: "s",
                        owner_kind: Owner::Snapshot,
                        format: "analysis_inputs",
                        format_version: 1,
                        envelope_id: "synthetic",
                        key_version: 1,
                        plaintext_bytes: 2,
                        plaintext_sha256: &hash(b"{}"),
                    })
                    .unwrap();
                self.publish("inputs", "analysis_inputs", b"{}");
            }
            let a = self
                .boot
                .start_bootstrap(&Start {
                    project_id: "p",
                    snapshot_id: "s",
                    source_artifact_id: "source",
                    kind,
                    analysis_inputs_artifact_id: if kind == Kind::Analyze {
                        Some("inputs")
                    } else {
                        None
                    },
                    parent: if kind == Kind::Analyze {
                        Some(Parent {
                            revision_id: None,
                            revision_no: 0,
                        })
                    } else {
                        None
                    },
                })
                .unwrap();
            let a = self
                .boot
                .admit_output(
                    &a,
                    &OutputClaim {
                        project_id: "p",
                        snapshot_id: "s",
                        job_id: &a.job_id,
                        attempt: a.attempt,
                        generation: a.generation,
                        process_token: &a.process_token,
                        sequence: 1,
                        slot_id: &a.output_slot_id,
                        format: &a.output_format,
                        plaintext_bytes: BODY.len() as u64,
                        plaintext_sha256: &hash(BODY),
                    },
                )
                .unwrap();
            self.publish(&a.output_artifact_id, &a.output_format, BODY);
            a
        }
        fn finish(&self, a: &Attempt, obs: CleanupObservation) -> Result<Attempt, Error> {
            self.boot
                .finish_output_observed(a, &a.output_artifact_id, &hash(BODY), 2, obs)
        }
        fn read(&self, a: &Attempt) -> Option<CleanupObservation> {
            self.boot
                .cleanup_observation(&a.project_id, &a.job_id, a.attempt)
                .unwrap()
        }
    }
    #[test]
    fn permission_unconfirmed_finishes_read_only_result_with_retained_warning() {
        let f = Fixture::new(true);
        let a = f.publishing_kind(Kind::Analyze);
        let obs = observation(GroupSignal::PermissionUnconfirmed);
        assert_eq!(f.finish(&a, obs).unwrap().state, State::Finished);
        assert_eq!(
            f.read(&a),
            Some(obs),
            "finished result must retain explicit cleanup uncertainty"
        );
        assert!(obs.warning().contains("UNCONFIRMED"));
    }
    #[test]
    fn every_signal_warns_and_none_is_a_descendant_tree_proof() {
        for signal in [
            GroupSignal::Delivered,
            GroupSignal::Absent,
            GroupSignal::PermissionUnconfirmed,
        ] {
            let f = Fixture::new(true);
            let a = f.publishing();
            let obs = observation(signal);
            f.finish(&a, obs).unwrap();
            assert_eq!(f.read(&a), Some(obs));
            assert_eq!(obs.warning(), "FW_BOOTSTRAP_CLEANUP_UNCONFIRMED");
        }
    }
    #[test]
    fn legacy_finish_keeps_old_schema_working_and_missing_observation_unknown() {
        for migrated in [false, true] {
            let f = Fixture::new(migrated);
            let a = f.publishing();
            assert_eq!(
                f.boot
                    .finish_output(&a, &a.output_artifact_id, &hash(BODY), 2)
                    .unwrap()
                    .state,
                State::Finished
            );
            if migrated {
                assert_eq!(f.read(&a), None);
            }
        }
    }
    #[test]
    fn unreaped_leader_cannot_finish_or_record_cleanup() {
        let f = Fixture::new(true);
        let a = f.publishing();
        assert_eq!(
            f.finish(
                &a,
                CleanupObservation {
                    leader_reaped: false,
                    group_signal: GroupSignal::Delivered
                }
            )
            .unwrap_err(),
            Error::State
        );
        assert_eq!(f.boot.get("p", &a.job_id).unwrap(), a);
        assert_eq!(f.read(&a), None);
    }
    #[test]
    fn stale_cancelled_retry_and_pending_delete_cannot_win_either_write() {
        for mode in 0..4 {
            let f = Fixture::new(true);
            let a = f.publishing();
            let expected = match mode {
                0 => {
                    let mut stale = a.clone();
                    stale.version -= 1;
                    stale
                }
                1 | 2 => {
                    let cancelled = f.boot.stop(&a, State::Cancelled).unwrap();
                    if mode == 2 {
                        f.boot.retry(&cancelled).unwrap();
                    }
                    a.clone()
                }
                _ => {
                    f.meta.request_deletion("p").unwrap();
                    a.clone()
                }
            };
            let before = f.boot.get("p", &a.job_id).unwrap();
            assert!(f
                .finish(&expected, observation(GroupSignal::Absent))
                .is_err());
            assert_eq!(f.boot.get("p", &a.job_id).unwrap(), before);
            assert_eq!(f.read(&a), None);
        }
    }
    #[test]
    fn observation_insert_failure_rolls_back_result_cas_too() {
        let f = Fixture::new(true);
        let a = f.publishing();
        f.db.lock().execute_batch("CREATE TRIGGER synthetic_reject BEFORE INSERT ON fw_migration_bootstrap_cleanup BEGIN SELECT RAISE(ABORT,'synthetic'); END;").unwrap();
        assert!(f.finish(&a, observation(GroupSignal::Delivered)).is_err());
        assert_eq!(f.boot.get("p", &a.job_id).unwrap(), a);
        assert_eq!(f.read(&a), None);
    }
    #[test]
    fn exact_attempt_fk_finite_schema_and_immutable_retention() {
        let f = Fixture::new(true);
        let a = f.publishing();
        let obs = observation(GroupSignal::Delivered);
        f.finish(&a, obs).unwrap();
        assert!(f.finish(&a, observation(GroupSignal::Absent)).is_err());
        assert_eq!(f.read(&a), Some(obs));
        f.meta.create_project("q", "synthetic", 1).unwrap();
        let db = f.db.lock();
        assert!(db.execute("INSERT OR REPLACE INTO fw_migration_bootstrap_cleanup(project_id,job_id,attempt,leader_reaped,group_signal) VALUES ('p',?1,1,1,'absent')", [&a.job_id]).is_err());
        let insert = "INSERT INTO fw_migration_bootstrap_cleanup(project_id,job_id,attempt,leader_reaped,group_signal) VALUES (?1,?2,?3,1,?4)";
        for (p, j, n, signal) in [
            ("p", a.job_id.as_str(), 1, "delivered"),
            ("q", a.job_id.as_str(), 1, "delivered"),
            ("p", "foreign", 1, "delivered"),
            ("p", a.job_id.as_str(), 2, "delivered"),
        ] {
            assert!(db.execute(insert, params![p, j, n, signal]).is_err());
        }
        // A second actual attempt ensures enum rejection is not just the duplicate PK.
        drop(db);
        let b = f.publishing();
        let db = f.db.lock();
        assert!(db
            .execute(insert, params!["p", b.job_id, 1, "tree_gone"])
            .is_err());
        assert!(db.execute("INSERT INTO fw_migration_bootstrap_cleanup(project_id,job_id,attempt,leader_reaped,group_signal) VALUES ('p',?1,1,2,'delivered')", [&b.job_id]).is_err());
        assert!(db
            .execute(
                "UPDATE fw_migration_bootstrap_cleanup SET group_signal='absent'",
                []
            )
            .is_err());
        assert!(db
            .execute("DELETE FROM fw_migration_bootstrap_cleanup", [])
            .is_err());
        let columns = db
            .prepare("PRAGMA table_info(fw_migration_bootstrap_cleanup)")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            columns,
            [
                "project_id",
                "job_id",
                "attempt",
                "leader_reaped",
                "group_signal"
            ]
        );
    }
    #[test]
    fn reopen_retains_warning_exact_queries_and_deletion_references_without_autorun() {
        let f = Fixture::new(true);
        let a = f.publishing();
        let obs = observation(GroupSignal::PermissionUnconfirmed);
        let finished = f.finish(&a, obs).unwrap();
        let conn = Connection::open(f.temp.path().join("synthetic.sqlite")).unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        let reopened = Store::new(Arc::new(Mutex::new(conn))).unwrap();
        assert_eq!(
            reopened.cleanup_observation("p", &a.job_id, 1).unwrap(),
            Some(obs)
        );
        assert_eq!(
            reopened.cleanup_observation("q", &a.job_id, 1).unwrap(),
            None
        );
        assert_eq!(
            reopened.cleanup_observation("p", "foreign", 1).unwrap(),
            None
        );
        assert_eq!(
            reopened.cleanup_observation("p", &a.job_id, 2).unwrap(),
            None
        );
        assert!(reopened.cleanup_observation("p", &a.job_id, 0).is_err());
        assert_eq!(reopened.get("p", &a.job_id).unwrap(), finished);
        assert!(reopened.incomplete("p", None).unwrap().is_empty());
        let refs = reopened.deletion_blockers("p").unwrap();
        assert_eq!(
            (
                refs.active_attempts,
                refs.retained_attempts,
                refs.output_bindings
            ),
            (0, 1, 1)
        );
        assert!(f
            .db
            .lock()
            .execute("DELETE FROM fw_migration_projects WHERE id='p'", [])
            .is_err());
    }
}
