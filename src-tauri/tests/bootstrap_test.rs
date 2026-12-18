//! Snapshot-bound bootstrap metadata, not a process/worker authority fixture.
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
#[expect(
    dead_code,
    reason = "This bootstrap harness borrows VaultLock without session consumers"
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
        artifact,
        artifact_store::{self, ArtifactSpec, Owner},
        bootstrap::*,
    };
    #[cfg(unix)]
    use super::{
        artifact_files,
        artifact_service::{Publication, Service},
        vault::VaultLock,
    };
    use parking_lot::Mutex;
    use rusqlite::Connection;
    use sha2::{Digest, Sha256};
    use std::sync::Arc;
    const SOURCE: &[u8] = b"synthetic source, not an invented inventory or conversion";
    const RESULT: &[u8] = b"synthetic assessment bytes; semantic body checks belong to caller";
    fn digest(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }
    fn artifact(
        meta: &artifact_store::Store,
        id: &str,
        owner: &str,
        kind: Owner,
        format: &str,
        bytes: &[u8],
    ) {
        meta.reserve_artifact(&ArtifactSpec {
            project_id: "p",
            id,
            owner_id: owner,
            owner_kind: kind,
            format,
            format_version: 1,
            envelope_id: "site.prod",
            key_version: 1,
            plaintext_bytes: bytes.len() as u64,
            plaintext_sha256: &digest(bytes),
        })
        .unwrap();
        meta.mark_published(
            "p",
            id,
            &digest(b"synthetic cipher descriptor, metadata only"),
            bytes.len() as u64 + 44,
        )
        .unwrap();
        meta.finish_publication(
            "p",
            id,
            &digest(b"synthetic cipher descriptor, metadata only"),
        )
        .unwrap();
    }
    struct Fixture {
        db: Arc<Mutex<Connection>>,
        meta: artifact_store::Store,
        boot: Store,
    }
    impl Fixture {
        fn new() -> Self {
            let conn = Connection::open_in_memory().unwrap();
            conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
            conn.execute_batch(include_str!(
                "../migrations/V0041__vault_and_recordings.sql"
            ))
            .unwrap();
            conn.execute_batch(include_str!("../migrations/V0110__firewall_migration.sql"))
                .unwrap();
            conn.execute_batch(include_str!(
                "../migrations/V0111__firewall_migration_bootstrap.sql"
            ))
            .unwrap();
            conn.execute_batch(include_str!(
                "../migrations/V0113__firewall_migration_diagnostics.sql"
            ))
            .unwrap();
            conn.execute("INSERT INTO vault_envelopes(id,name,kdf_params_json,salt_blob) VALUES ('site.prod','synthetic','{}',?1)",[vec![0u8;16]]).unwrap();
            let db = Arc::new(Mutex::new(conn));
            let meta = artifact_store::Store::new(db.clone()).unwrap();
            meta.create_project("p", "site.prod", 1).unwrap();
            meta.reserve_owner("p", "s", Owner::Snapshot).unwrap();
            artifact(&meta, "src", "s", Owner::Snapshot, "source_text", SOURCE);
            meta.record_snapshot("p", "s", "src").unwrap();
            let boot = Store::new(db.clone()).unwrap();
            Self { db, meta, boot }
        }
        fn start(&self, kind: Kind) -> Attempt {
            if kind == Kind::Analyze {
                artifact(
                    &self.meta,
                    "inputs",
                    "s",
                    Owner::Snapshot,
                    "analysis_inputs",
                    b"{}",
                );
            }
            self.boot
                .start_bootstrap(&Start {
                    project_id: "p",
                    snapshot_id: "s",
                    source_artifact_id: "src",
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
                .unwrap()
        }
        fn revision(&self) {
            self.meta.reserve_owner("p", "r", Owner::Revision).unwrap();
            artifact(
                &self.meta,
                "conversion",
                "r",
                Owner::Revision,
                "conversion_revision",
                b"synthetic conversion bytes",
            );
            self.meta
                .append_revision("p", "r", "s", "conversion", 0)
                .unwrap();
        }
        #[cfg(unix)]
        fn publish(&self, a: &Attempt) -> tempfile::TempDir {
            use std::{os::unix::fs::PermissionsExt, sync::atomic::AtomicBool, time::Duration};
            use zeroize::Zeroizing;
            let temp = tempfile::Builder::new()
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap();
            let lock = Arc::new(VaultLock::new(Duration::from_secs(60)));
            lock.unlock("site.prod", Zeroizing::new([7; 32]), "synthetic".into());
            let service = Service::new(
                self.meta.clone(),
                artifact_files::Store::new(temp.path().join("migration-only")).unwrap(),
                lock,
            );
            let cancel = AtomicBool::new(false);
            service
                .publish(
                    &Publication {
                        project_id: &a.project_id,
                        artifact_id: &a.output_artifact_id,
                        owner_id: &a.snapshot_id,
                        owner_kind: Owner::Snapshot,
                        format: &a.output_format,
                        format_version: 1,
                    },
                    RESULT,
                    None,
                    &cancel,
                )
                .unwrap();
            assert_eq!(
                service
                    .read(&a.project_id, &a.output_artifact_id, &cancel)
                    .unwrap()
                    .as_slice(),
                RESULT
            );
            // Native caller's real role-body/schema checks must precede finish_output;
            // this fixture checks synthetic expected bytes only, not a future schema.
            temp
        }
        #[cfg(not(unix))]
        fn publish(&self, a: &Attempt) -> tempfile::TempDir {
            self.meta
                .mark_published(
                    &a.project_id,
                    &a.output_artifact_id,
                    &digest(b"synthetic descriptor"),
                    RESULT.len() as u64 + 44,
                )
                .unwrap();
            self.meta
                .finish_publication(
                    &a.project_id,
                    &a.output_artifact_id,
                    &digest(b"synthetic descriptor"),
                )
                .unwrap();
            tempfile::tempdir().unwrap() // metadata-only fixture, not non-Unix storage proof
        }
    }
    fn claim<'a>(a: &'a Attempt, hash: &'a str) -> OutputClaim<'a> {
        OutputClaim {
            project_id: &a.project_id,
            snapshot_id: &a.snapshot_id,
            job_id: &a.job_id,
            attempt: a.attempt,
            generation: a.generation,
            process_token: &a.process_token,
            sequence: a.last_sequence + 1,
            slot_id: &a.output_slot_id,
            format: &a.output_format,
            plaintext_bytes: RESULT.len() as u64,
            plaintext_sha256: hash,
        }
    }

    #[test]
    fn discovery_starts_from_immutable_source_without_revision_or_inventory() {
        let f = Fixture::new();
        assert!(f.meta.project("p").unwrap().current_revision_id.is_none());
        assert!(f
            .meta
            .start_attempt("p", "execution", "invented", 0)
            .is_err());
        let a = f.start(Kind::Discover);
        assert_eq!(a.kind, Kind::Discover);
        assert_eq!(a.state, State::Running);
        assert_eq!(
            (a.attempt, a.generation, a.version, a.last_sequence),
            (1, 1, 0, 0)
        );
        assert!(a.parent_revision_id.is_none());
        assert!(a.expected_revision_no.is_none());
        assert_eq!(a.source_sha256, digest(SOURCE));
        assert_eq!(a.output_format, "source_inventory");
        assert_ne!(a.output_slot_id, a.output_artifact_id);
        assert_ne!(a.process_token, a.job_id);
        assert!(f.meta.artifact("p", &a.output_artifact_id).is_err());
        assert_eq!(
            f.db.lock()
                .query_row(
                    "SELECT count(*) FROM fw_migration_history WHERE kind='revision'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
    }
    #[test]
    fn analysis_requires_native_inputs_and_exact_optional_parent_cas() {
        let f = Fixture::new();
        let a = f.start(Kind::Analyze);
        assert_eq!(a.analysis_inputs_artifact_id.as_deref(), Some("inputs"));
        assert_eq!(a.expected_revision_no, Some(0));
        f.revision();
        let stale = Start {
            project_id: "p",
            snapshot_id: "s",
            source_artifact_id: "src",
            kind: Kind::Analyze,
            analysis_inputs_artifact_id: Some("inputs"),
            parent: Some(Parent {
                revision_id: None,
                revision_no: 0,
            }),
        };
        assert_eq!(f.boot.start_bootstrap(&stale).unwrap_err(), Error::Parent);
        let current = Start {
            parent: Some(Parent {
                revision_id: Some("r"),
                revision_no: 1,
            }),
            ..stale
        };
        assert_eq!(
            f.boot
                .start_bootstrap(&current)
                .unwrap()
                .parent_revision_id
                .as_deref(),
            Some("r")
        );
        assert!(f
            .boot
            .start_bootstrap(&Start {
                analysis_inputs_artifact_id: None,
                ..current
            })
            .is_err());
        assert!(f
            .boot
            .start_bootstrap(&Start {
                parent: None,
                ..current
            })
            .is_err());
    }
    #[test]
    fn source_snapshot_project_input_and_role_claims_are_not_interchangeable() {
        let f = Fixture::new();
        f.meta.create_project("q", "site.prod", 1).unwrap();
        artifact(&f.meta, "wrong", "s", Owner::Snapshot, "scope", b"{}");
        let start = Start {
            project_id: "p",
            snapshot_id: "s",
            source_artifact_id: "src",
            kind: Kind::Discover,
            analysis_inputs_artifact_id: None,
            parent: None,
        };
        assert!(f
            .boot
            .start_bootstrap(&Start {
                source_artifact_id: "wrong",
                ..start
            })
            .is_err());
        assert!(f
            .boot
            .start_bootstrap(&Start {
                project_id: "q",
                ..start
            })
            .is_err());
        assert!(f
            .boot
            .start_bootstrap(&Start {
                kind: Kind::Analyze,
                analysis_inputs_artifact_id: Some("wrong"),
                parent: Some(Parent {
                    revision_id: None,
                    revision_no: 0
                }),
                ..start
            })
            .is_err());
        assert!(f
            .boot
            .start_bootstrap(&Start {
                analysis_inputs_artifact_id: Some("wrong"),
                ..start
            })
            .is_err());
        f.meta.reserve_owner("p", "other", Owner::Snapshot).unwrap();
        artifact(
            &f.meta,
            "other_inputs",
            "other",
            Owner::Snapshot,
            "analysis_inputs",
            b"{}",
        );
        assert!(f
            .boot
            .start_bootstrap(&Start {
                kind: Kind::Analyze,
                analysis_inputs_artifact_id: Some("other_inputs"),
                parent: Some(Parent {
                    revision_id: None,
                    revision_no: 0
                }),
                ..start
            })
            .is_err());
    }
    #[test]
    fn admission_compares_identity_sequence_slot_role_bounds_and_binds_before_io() {
        let f = Fixture::new();
        let a = f.start(Kind::Discover);
        let hash = digest(RESULT);
        for bad in [
            OutputClaim {
                snapshot_id: "foreign",
                ..claim(&a, &hash)
            },
            OutputClaim {
                process_token: "foreign",
                ..claim(&a, &hash)
            },
            OutputClaim {
                job_id: "foreign",
                ..claim(&a, &hash)
            },
            OutputClaim {
                project_id: "foreign",
                ..claim(&a, &hash)
            },
            OutputClaim {
                attempt: 2,
                ..claim(&a, &hash)
            },
            OutputClaim {
                generation: 2,
                ..claim(&a, &hash)
            },
            OutputClaim {
                slot_id: "foreign",
                ..claim(&a, &hash)
            },
            OutputClaim {
                sequence: 2,
                ..claim(&a, &hash)
            },
        ] {
            assert!(f.boot.admit_output(&a, &bad).is_err());
        }
        for role in [
            "execution_manifest",
            "source_assessment",
            "execution_approval",
            "worker_message",
            "analysis_frame",
            "analysis_inputs",
            "resource_body",
        ] {
            assert!(f
                .boot
                .admit_output(
                    &a,
                    &OutputClaim {
                        format: role,
                        ..claim(&a, &hash)
                    }
                )
                .is_err());
        }
        assert!(f
            .boot
            .admit_output(
                &a,
                &OutputClaim {
                    plaintext_bytes: 128 * 1024 * 1024 + 1,
                    ..claim(&a, &hash)
                }
            )
            .is_err());
        assert!(f
            .boot
            .admit_output(
                &a,
                &OutputClaim {
                    plaintext_bytes: u64::MAX,
                    ..claim(&a, &hash)
                }
            )
            .is_err());
        assert!(f
            .boot
            .admit_output(
                &a,
                &OutputClaim {
                    plaintext_sha256: "not a digest",
                    ..claim(&a, &hash)
                }
            )
            .is_err());
        let publishing = f.boot.admit_output(&a, &claim(&a, &hash)).unwrap();
        assert_eq!(
            (
                publishing.state,
                publishing.version,
                publishing.last_sequence
            ),
            (State::Publishing, 1, 1)
        );
        let native = f.meta.artifact("p", &a.output_artifact_id).unwrap();
        assert_eq!(
            (
                native.state.as_str(),
                native.owner_kind.as_str(),
                native.owner_id.as_str()
            ),
            ("reserved", "snapshot", "s")
        );
        assert_eq!(native.format, a.output_format);
        assert_eq!(native.plaintext_sha256, hash);
        assert_eq!(
            f.boot
                .output("p", &a.job_id, a.attempt)
                .unwrap()
                .artifact_id,
            a.output_artifact_id
        );
        assert!(f.boot.admit_output(&a, &claim(&a, &hash)).is_err());
    }
    #[test]
    fn failed_slot_binding_rolls_back_artifact_reservation_and_state_together() {
        let f = Fixture::new();
        let a = f.start(Kind::Discover);
        let hash = digest(RESULT);
        f.db.lock().execute_batch("CREATE TRIGGER reject_slot BEFORE INSERT ON fw_migration_bootstrap_outputs BEGIN SELECT RAISE(ABORT,'synthetic slot failure'); END;").unwrap();
        assert!(f.boot.admit_output(&a, &claim(&a, &hash)).is_err());
        assert!(f.meta.artifact("p", &a.output_artifact_id).is_err());
        assert!(f.boot.output("p", &a.job_id, a.attempt).is_err());
        assert_eq!(f.boot.get("p", &a.job_id).unwrap(), a);
        f.db.lock()
            .execute_batch("DROP TRIGGER reject_slot")
            .unwrap();
        assert_eq!(
            f.boot.admit_output(&a, &claim(&a, &hash)).unwrap().state,
            State::Publishing
        );
    }
    #[test]
    fn result_acceptance_waits_for_native_publication_and_exact_hash_and_cas() {
        let f = Fixture::new();
        let a = f.start(Kind::Discover);
        let hash = digest(RESULT);
        assert!(f
            .boot
            .finish_output(&a, &a.output_artifact_id, &hash, 2)
            .is_err());
        let publishing = f.boot.admit_output(&a, &claim(&a, &hash)).unwrap();
        assert!(f
            .boot
            .finish_output(&publishing, &a.output_artifact_id, &hash, 2)
            .is_err());
        let _storage = f.publish(&publishing);
        f.revision(); // discovery stays snapshot-bound even when a current revision appears
        assert!(f
            .boot
            .finish_output(
                &publishing,
                &a.output_artifact_id,
                &digest(b"different body"),
                2
            )
            .is_err());
        assert!(f
            .boot
            .finish_output(&publishing, &a.output_artifact_id, &hash, 1)
            .is_err());
        let finished = f
            .boot
            .finish_output(&publishing, &a.output_artifact_id, &hash, 2)
            .unwrap();
        assert_eq!((finished.state, finished.version), (State::Finished, 2));
        assert_eq!(
            finished.result_artifact_id.as_deref(),
            Some(a.output_artifact_id.as_str())
        );
        assert_eq!(finished.result_sha256.as_deref(), Some(hash.as_str()));
        assert!(f
            .boot
            .finish_output(&publishing, &a.output_artifact_id, &hash, 2)
            .is_err());
    }
    #[test]
    fn parent_change_rejects_analysis_result_without_rewriting_or_erasing_artifact() {
        let f = Fixture::new();
        let a = f.start(Kind::Analyze);
        let hash = digest(RESULT);
        let publishing = f.boot.admit_output(&a, &claim(&a, &hash)).unwrap();
        let _storage = f.publish(&publishing);
        f.revision();
        assert_eq!(
            f.boot
                .finish_output(&publishing, &a.output_artifact_id, &hash, 2)
                .unwrap_err(),
            Error::Parent
        );
        assert_eq!(
            f.meta.artifact("p", &a.output_artifact_id).unwrap().state,
            "finished"
        );
        assert_eq!(f.boot.get("p", &a.job_id).unwrap().state, State::Publishing);
        let stopped = f.boot.stop(&publishing, State::Interrupted).unwrap();
        assert_eq!(f.boot.retry(&stopped).unwrap_err(), Error::Parent);
    }
    #[test]
    fn cancelled_and_old_attempt_publications_cannot_win_new_slot_or_result() {
        let f = Fixture::new();
        let a = f.start(Kind::Discover);
        let hash = digest(RESULT);
        let publishing = f.boot.admit_output(&a, &claim(&a, &hash)).unwrap();
        let cancelled = f.boot.stop(&publishing, State::Cancelled).unwrap();
        assert_eq!((cancelled.version, cancelled.last_sequence), (2, 1)); // local CAS is not wire sequence
        let _storage = f.publish(&publishing);
        assert!(f
            .boot
            .finish_output(&publishing, &a.output_artifact_id, &hash, 2)
            .is_err());
        assert!(f
            .boot
            .finish_output(&cancelled, &a.output_artifact_id, &hash, 2)
            .is_err());
        let retry = f.boot.retry(&cancelled).unwrap();
        assert_eq!((retry.attempt, retry.generation), (2, 2));
        assert_ne!(retry.output_slot_id, a.output_slot_id);
        assert_ne!(retry.output_artifact_id, a.output_artifact_id);
        assert_ne!(retry.process_token, a.process_token);
        assert!(f.boot.admit_output(&retry, &claim(&a, &hash)).is_err());
        assert!(f
            .boot
            .finish_output(&cancelled, &a.output_artifact_id, &hash, 2)
            .is_err());
        assert_eq!(
            f.boot
                .output("p", &a.job_id, a.attempt)
                .unwrap()
                .artifact_id,
            a.output_artifact_id
        );
        let counts = f.boot.deletion_blockers("p").unwrap();
        assert_eq!(counts.retained_attempts, 2);
        assert_eq!(counts.output_bindings, 1);
    }
    #[test]
    fn pending_delete_and_restart_pages_preserve_bootstrap_blockers_without_autorun() {
        let f = Fixture::new();
        for _ in 0..130 {
            f.start(Kind::Discover);
        }
        let first = f.boot.incomplete("p", None).unwrap();
        assert_eq!(first.len(), 128);
        let second = f
            .boot
            .incomplete("p", Some(&first.last().unwrap().job_id))
            .unwrap();
        assert_eq!(second.len(), 2);
        let ordinary = f.meta.request_deletion("p").unwrap();
        assert_eq!(ordinary.active_or_uncertain_jobs, 0);
        let counts = f.boot.deletion_blockers("p").unwrap();
        assert_eq!(
            (counts.active_attempts, counts.retained_attempts),
            (130, 130)
        );
        let restored = Store::new(f.db.clone()).unwrap();
        assert_eq!(restored.incomplete("p", None).unwrap().len(), 128);
        let a = &first[0];
        let hash = digest(RESULT);
        assert!(restored.admit_output(a, &claim(a, &hash)).is_err());
        assert!(restored
            .start_bootstrap(&Start {
                project_id: "p",
                snapshot_id: "s",
                source_artifact_id: "src",
                kind: Kind::Discover,
                analysis_inputs_artifact_id: None,
                parent: None
            })
            .is_err());
        assert_eq!(
            restored.stop(a, State::Interrupted).unwrap().state,
            State::Interrupted
        );
        assert!(f
            .db
            .lock()
            .execute("DELETE FROM fw_migration_projects WHERE id='p'", [])
            .is_err());
    }
    #[test]
    fn native_attempts_bindings_and_result_fields_are_immutable_and_errors_owned() {
        let f = Fixture::new();
        let a = f.start(Kind::Discover);
        let hash = digest(RESULT);
        f.boot.admit_output(&a, &claim(&a, &hash)).unwrap();
        assert!(f
            .db
            .lock()
            .execute(
                "UPDATE fw_migration_bootstrap_attempts SET process_token='forged' WHERE job_id=?1",
                [&a.job_id]
            )
            .is_err());
        assert!(f
            .db
            .lock()
            .execute(
                "DELETE FROM fw_migration_bootstrap_attempts WHERE job_id=?1",
                [&a.job_id]
            )
            .is_err());
        assert!(f
            .db
            .lock()
            .execute("DELETE FROM fw_migration_bootstrap_outputs", [])
            .is_err());
        for error in [
            Error::Input,
            Error::Missing,
            Error::Conflict,
            Error::Identity,
            Error::Parent,
            Error::State,
            Error::Bounds,
            Error::Metadata,
        ] {
            assert!(error.to_string().starts_with("FW_BOOTSTRAP_"));
            assert_eq!(format!("{error:?}"), error.to_string());
        }
    }
    #[test]
    fn new_protected_roles_are_closed_capped_and_keep_version_one_only() {
        for (format, cap) in [
            ("source_assessment", 128 * 1024 * 1024),
            ("analysis_inputs", 128 * 1024 * 1024),
            ("analysis_frame", 65536),
        ] {
            let ctx = artifact::Context::new("p", "snapshot", "s", "a", format, 1).unwrap();
            assert_eq!(
                artifact::checked_envelope_len(&ctx, cap).unwrap(),
                cap as usize + 44
            );
            assert!(artifact::checked_envelope_len(&ctx, cap + 1).is_err());
            assert!(artifact::Context::new("p", "snapshot", "s", "a", format, 2).is_err());
        }
    }
}
