//! Leaf shims only: actual native metadata/files/AEAD/VaultLock implementations.
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
#[expect(
    dead_code,
    reason = "This service harness borrows VaultLock without session consumers"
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
pub mod firewall_migration {
    pub use crate::{
        artifact, artifact_files as files, artifact_service as service, artifact_store as store,
    };
}

#[cfg(all(test, unix))]
mod tests {
    use super::{
        artifact, artifact_files,
        artifact_service::{Error, Publication, Service},
        artifact_store::{self, ArtifactSpec, Job, JobState, Owner},
        vault::VaultLock,
    };
    use parking_lot::Mutex;
    use rusqlite::{params, Connection};
    use sha2::{Digest, Sha256};
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        path::PathBuf,
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        },
        time::Duration,
    };
    use tempfile::TempDir;
    use zeroize::Zeroizing;
    const BODY: &[u8] = b"synthetic private configuration body must remain encrypted";
    const ENVELOPE: &str = "site.prod";

    struct Fixture {
        _temp: TempDir,
        root: PathBuf,
        db: Arc<Mutex<Connection>>,
        repo: artifact_store::Store,
        vault: Arc<VaultLock>,
        service: Service,
        cancel: AtomicBool,
    }
    impl Fixture {
        fn new(version: u32, timeout: Duration, unlocked: bool) -> Self {
            let temp = tempfile::Builder::new()
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap();
            let root = temp.path().join("migration-only");
            let conn = Connection::open_in_memory().unwrap();
            conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
            conn.execute_batch(include_str!(
                "../migrations/V0041__vault_and_recordings.sql"
            ))
            .unwrap();
            conn.execute_batch(include_str!("../migrations/V0110__firewall_migration.sql"))
                .unwrap();
            conn.execute("INSERT INTO vault_envelopes(id,name,kdf_params_json,salt_blob) VALUES (?1,'synthetic','{}',?2)",params![ENVELOPE,vec![0u8;16]]).unwrap();
            let db = Arc::new(Mutex::new(conn));
            let repo = artifact_store::Store::new(db.clone()).unwrap();
            repo.create_project("p", ENVELOPE, version).unwrap();
            repo.reserve_owner("p", "s", Owner::Snapshot).unwrap();
            let vault = Arc::new(VaultLock::new(timeout));
            if unlocked {
                vault.unlock(ENVELOPE, Zeroizing::new([7; 32]), "synthetic".into());
            }
            let service = Service::new(
                repo.clone(),
                artifact_files::Store::new(&root).unwrap(),
                vault.clone(),
            );
            Self {
                _temp: temp,
                root,
                db,
                repo,
                vault,
                service,
                cancel: AtomicBool::new(false),
            }
        }
        fn ready() -> Self {
            Self::new(1, Duration::from_secs(60), true)
        }
        fn publish(
            &self,
            id: &str,
            bytes: &[u8],
        ) -> Result<artifact_store::ArtifactMetadata, Error> {
            self.service.publish(&plan(id), bytes, None, &self.cancel)
        }
        fn count(&self) -> usize {
            fs::read_dir(&self.root).unwrap().count()
        }
        fn run(&self) -> Job {
            self.publish("source", BODY).unwrap();
            self.repo.record_snapshot("p", "s", "source").unwrap();
            self.repo.reserve_owner("p", "r", Owner::Revision).unwrap();
            let p = Publication {
                artifact_id: "conversion",
                owner_id: "r",
                owner_kind: Owner::Revision,
                format: "conversion_revision",
                ..plan("conversion")
            };
            self.service.publish(&p, b"{}", None, &self.cancel).unwrap();
            self.repo
                .append_revision("p", "r", "s", "conversion", 0)
                .unwrap();
            self.repo.start_attempt("p", "run", "r", 0).unwrap()
        }
        fn seed_blob(&self, wrong_context: bool, wrong_plain_hash: bool) {
            let hash = if wrong_plain_hash {
                "a".repeat(64)
            } else {
                hex::encode(Sha256::digest(BODY))
            };
            self.repo
                .reserve_artifact(&ArtifactSpec {
                    project_id: "p",
                    id: "a",
                    owner_id: "s",
                    owner_kind: Owner::Snapshot,
                    format: "source_text",
                    format_version: 1,
                    envelope_id: ENVELOPE,
                    key_version: 1,
                    plaintext_bytes: BODY.len() as u64,
                    plaintext_sha256: &hash,
                })
                .unwrap();
            let ctx = artifact::Context::new(
                "p",
                "snapshot",
                if wrong_context { "different" } else { "s" },
                "a",
                "source_text",
                1,
            )
            .unwrap();
            let blob = artifact_files::Store::new(&self.root)
                .unwrap()
                .publish(&Zeroizing::new([7; 32]), &ctx, BODY)
                .unwrap();
            self.repo
                .mark_published("p", "a", &blob.sha256, blob.bytes)
                .unwrap();
            self.repo
                .finish_publication("p", "a", &blob.sha256)
                .unwrap();
        }
    }
    fn plan(id: &str) -> Publication<'_> {
        Publication {
            project_id: "p",
            artifact_id: id,
            owner_kind: Owner::Snapshot,
            owner_id: "s",
            format: "source_text",
            format_version: 1,
        }
    }
    fn message(id: &str) -> Publication<'_> {
        Publication {
            owner_id: "run",
            owner_kind: Owner::Run,
            format: "worker_message",
            ..plan(id)
        }
    }

    #[test]
    fn native_publish_readback_and_idempotency_store_ciphertext_only() {
        let f = Fixture::ready();
        let first = f.publish("a", BODY).unwrap();
        assert_eq!(first.state, "finished");
        assert_eq!(first.envelope_id, ENVELOPE);
        assert_eq!(first.plaintext_sha256, hex::encode(Sha256::digest(BODY)));
        assert_eq!(first.plaintext_bytes, BODY.len() as u64);
        assert_eq!(first.cipher_bytes, Some(BODY.len() as u64 + 44));
        assert_eq!(
            f.service.read("p", "a", &f.cancel).unwrap().as_slice(),
            BODY
        );
        let second = f.publish("a", BODY).unwrap();
        assert_eq!(first, second);
        assert_eq!(f.count(), 1);
        let cipher = fs::read(f.root.join(first.cipher_sha256.as_ref().unwrap())).unwrap();
        assert_eq!(&cipher[..8], b"TFWMIG01");
        assert!(!cipher.windows(BODY.len()).any(|window| window == BODY));
        assert_eq!(
            f.db.lock()
                .query_row("SELECT count(*) FROM fw_migration_history", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            f.db.lock()
                .query_row("SELECT count(*) FROM fw_migration_jobs", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn locked_expired_and_other_unlocked_envelopes_never_fall_back_or_leak() {
        let f = Fixture::new(1, Duration::from_secs(60), false);
        f.vault
            .unlock("different", Zeroizing::new([7; 32]), "synthetic".into());
        assert_eq!(f.publish("a", BODY).unwrap_err(), Error::Locked);
        assert_eq!(f.repo.artifact("p", "a").unwrap().state, "reserved");
        assert_eq!(f.count(), 0);
        let expired = Fixture::new(1, Duration::ZERO, true);
        assert_eq!(expired.publish("a", BODY).unwrap_err(), Error::Locked);
        assert_eq!(expired.count(), 0);
        let f = Fixture::ready();
        f.publish("a", BODY).unwrap();
        f.vault.lock(ENVELOPE);
        assert_eq!(
            f.service.read("p", "a", &f.cancel).unwrap_err(),
            Error::Locked
        );
    }

    #[test]
    fn unsupported_generation_missing_owner_and_unexpected_job_reject_before_files() {
        let unsupported = Fixture::new(2, Duration::from_secs(60), true);
        assert_eq!(
            unsupported.publish("a", BODY).unwrap_err(),
            Error::UnsupportedKeyVersion
        );
        assert!(unsupported.repo.artifact("p", "a").is_err());
        assert_eq!(unsupported.count(), 0);
        let f = Fixture::ready();
        let missing = Publication {
            owner_id: "not_native",
            ..plan("a")
        };
        assert!(f.service.publish(&missing, BODY, None, &f.cancel).is_err());
        assert!(f.repo.artifact("p", "a").is_err());
        assert_eq!(f.count(), 0);
        let fake = Job {
            project_id: "p".into(),
            run_id: "run".into(),
            revision_id: "r".into(),
            attempt: 1,
            generation: 1,
            sequence: 0,
            state: JobState::Running,
        };
        assert_eq!(
            f.service
                .publish(&plan("a"), BODY, Some(&fake), &f.cancel)
                .unwrap_err(),
            Error::Binding
        );
        assert_eq!(
            f.service
                .publish(&message("a"), BODY, None, &f.cancel)
                .unwrap_err(),
            Error::Binding
        );
        assert_eq!(
            f.db.lock()
                .query_row("SELECT count(*) FROM fw_migration_owners", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn same_artifact_cannot_be_rebound_to_new_bytes_owner_role_or_project() {
        let f = Fixture::ready();
        let original = f.publish("a", BODY).unwrap();
        assert_eq!(f.publish("a", b"different").unwrap_err(), Error::Body);
        let wrong_role = Publication {
            format: "source_inventory",
            ..plan("a")
        };
        assert_eq!(
            f.service
                .publish(&wrong_role, BODY, None, &f.cancel)
                .unwrap_err(),
            Error::Binding
        );
        f.repo.reserve_owner("p", "s2", Owner::Snapshot).unwrap();
        let wrong_owner = Publication {
            owner_id: "s2",
            ..plan("a")
        };
        assert_eq!(
            f.service
                .publish(&wrong_owner, BODY, None, &f.cancel)
                .unwrap_err(),
            Error::Binding
        );
        f.repo.create_project("q", ENVELOPE, 1).unwrap();
        f.repo.reserve_owner("q", "qs", Owner::Snapshot).unwrap();
        let other = Publication {
            project_id: "q",
            owner_id: "qs",
            ..plan("a")
        };
        assert!(f.service.publish(&other, BODY, None, &f.cancel).is_err());
        assert_eq!(f.repo.artifact("p", "a").unwrap(), original);
        assert_eq!(f.count(), 1);
    }

    #[test]
    fn known_published_descriptor_is_verified_then_finished_without_original_body() {
        let f = Fixture::ready();
        f.db.lock().execute_batch("CREATE TRIGGER stop_finish BEFORE UPDATE ON fw_migration_artifacts WHEN NEW.state='finished' BEGIN SELECT RAISE(ABORT,'synthetic finish failure'); END;").unwrap();
        assert_eq!(f.publish("a", BODY).unwrap_err(), Error::Metadata);
        assert_eq!(f.repo.artifact("p", "a").unwrap().state, "published");
        assert_eq!(f.count(), 1);
        assert_eq!(
            f.service.read("p", "a", &f.cancel).unwrap_err(),
            Error::Incomplete
        );
        f.db.lock()
            .execute_batch("DROP TRIGGER stop_finish")
            .unwrap();
        assert_eq!(
            f.service
                .recover_known("p", "a", None, &f.cancel)
                .unwrap()
                .state,
            "finished"
        );
        assert_eq!(
            f.service.read("p", "a", &f.cancel).unwrap().as_slice(),
            BODY
        );
        assert_eq!(
            f.service
                .recover_known("p", "a", None, &f.cancel)
                .unwrap()
                .state,
            "finished"
        );
        assert_eq!(f.count(), 1);
    }

    #[test]
    fn unrecorded_blob_window_retains_orphan_and_requires_original_matching_bytes() {
        let f = Fixture::ready();
        f.db.lock().execute_batch("CREATE TRIGGER stop_record BEFORE UPDATE ON fw_migration_artifacts WHEN NEW.state='published' BEGIN SELECT RAISE(ABORT,'synthetic descriptor failure'); END;").unwrap();
        assert_eq!(f.publish("a", BODY).unwrap_err(), Error::Metadata);
        let reserved = f.repo.artifact("p", "a").unwrap();
        assert_eq!(reserved.state, "reserved");
        assert!(reserved.cipher_sha256.is_none());
        assert_eq!(f.count(), 1);
        assert_eq!(
            f.service
                .recover_known("p", "a", None, &f.cancel)
                .unwrap_err(),
            Error::Incomplete
        );
        assert_eq!(
            f.publish("a", b"not original bytes").unwrap_err(),
            Error::Body
        );
        f.db.lock()
            .execute_batch("DROP TRIGGER stop_record")
            .unwrap();
        f.publish("a", BODY).unwrap();
        assert_eq!(f.count(), 2); // new nonce/new blob; unknown prior orphan is never adopted/deleted
        assert_eq!(
            f.service.read("p", "a", &f.cancel).unwrap().as_slice(),
            BODY
        );
    }

    #[test]
    fn reserve_failure_and_cancellation_never_publish_or_erase_evidence() {
        let f = Fixture::ready();
        f.db.lock().execute_batch("CREATE TRIGGER stop_reserve BEFORE INSERT ON fw_migration_artifacts BEGIN SELECT RAISE(ABORT,'synthetic reserve failure'); END;").unwrap();
        assert_eq!(f.publish("a", BODY).unwrap_err(), Error::Metadata);
        assert_eq!(f.count(), 0);
        assert!(f.repo.artifact("p", "a").is_err());
        f.cancel.store(true, Ordering::Release);
        assert_eq!(f.publish("a", BODY).unwrap_err(), Error::Cancelled);
        assert_eq!(f.count(), 0);
        let f = Fixture::new(1, Duration::from_secs(60), false);
        assert_eq!(f.publish("a", BODY).unwrap_err(), Error::Locked);
        f.cancel.store(true, Ordering::Release);
        assert_eq!(f.publish("a", BODY).unwrap_err(), Error::Cancelled);
        assert_eq!(
            f.service
                .recover_known("p", "a", None, &f.cancel)
                .unwrap_err(),
            Error::Cancelled
        );
        assert_eq!(f.repo.artifact("p", "a").unwrap().state, "reserved");
        assert_eq!(f.count(), 0);
    }

    #[test]
    fn missing_known_blob_and_corruption_never_trigger_automatic_republication() {
        let f = Fixture::ready();
        f.db.lock().execute_batch("CREATE TRIGGER stop_finish BEFORE UPDATE ON fw_migration_artifacts WHEN NEW.state='finished' BEGIN SELECT RAISE(ABORT,'synthetic finish failure'); END;").unwrap();
        assert_eq!(f.publish("a", BODY).unwrap_err(), Error::Metadata);
        let meta = f.repo.artifact("p", "a").unwrap();
        fs::remove_file(f.root.join(meta.cipher_sha256.unwrap())).unwrap();
        f.db.lock()
            .execute_batch("DROP TRIGGER stop_finish")
            .unwrap();
        assert_eq!(
            f.service
                .recover_known("p", "a", None, &f.cancel)
                .unwrap_err(),
            Error::Blob
        );
        assert_eq!(f.publish("a", BODY).unwrap_err(), Error::Blob);
        assert_eq!(f.count(), 0);
        assert_eq!(f.repo.artifact("p", "a").unwrap().state, "published");
        let f = Fixture::ready();
        let meta = f.publish("a", BODY).unwrap();
        let path = f.root.join(meta.cipher_sha256.unwrap());
        let mut cipher = fs::read(&path).unwrap();
        let last = cipher.len() - 1;
        cipher[last] ^= 1;
        fs::write(path, cipher).unwrap();
        assert_eq!(
            f.service.read("p", "a", &f.cancel).unwrap_err(),
            Error::Blob
        );
    }

    #[test]
    fn read_uses_native_aad_and_plain_hash_and_rechecks_actual_unlock_key() {
        let f = Fixture::ready();
        f.seed_blob(true, false);
        assert_eq!(
            f.service.read("p", "a", &f.cancel).unwrap_err(),
            Error::Blob
        );
        let f = Fixture::ready();
        f.seed_blob(false, true);
        assert_eq!(
            f.service.read("p", "a", &f.cancel).unwrap_err(),
            Error::Body
        );
        let f = Fixture::ready();
        f.publish("a", BODY).unwrap();
        f.vault
            .unlock(ENVELOPE, Zeroizing::new([8; 32]), "synthetic".into());
        assert_eq!(
            f.service.read("p", "a", &f.cancel).unwrap_err(),
            Error::Blob
        );
    }

    #[test]
    fn pending_delete_late_run_evidence_requires_exact_current_job_and_is_not_an_ack() {
        let f = Fixture::ready();
        let first = f.run();
        assert_eq!(
            f.service
                .publish(&message("missing_job"), BODY, None, &f.cancel)
                .unwrap_err(),
            Error::Binding
        );
        f.service
            .publish(&message("msg1"), BODY, Some(&first), &f.cancel)
            .unwrap();
        let done = f
            .repo
            .checkpoint(&first, "msg1", JobState::Finished)
            .unwrap();
        let second = f.repo.start_attempt("p", "run", "r", done.attempt).unwrap();
        assert_eq!(
            f.service
                .publish(&message("stale"), BODY, Some(&first), &f.cancel)
                .unwrap_err(),
            Error::Binding
        );
        assert_eq!(
            f.service
                .publish(&message("msg1"), BODY, Some(&second), &f.cancel)
                .unwrap_err(),
            Error::Binding
        );
        assert_eq!(
            f.service.read("p", "msg1", &f.cancel).unwrap().as_slice(),
            BODY
        ); // historical verified read is not job admission
        f.repo.request_deletion("p").unwrap();
        assert_eq!(f.publish("new_source", BODY).unwrap_err(), Error::State);
        let wrong_role = Publication {
            format: "resource_body",
            ..message("bad_late")
        };
        assert_eq!(
            f.service
                .publish(&wrong_role, BODY, Some(&second), &f.cancel)
                .unwrap_err(),
            Error::State
        );
        f.service
            .publish(&message("late"), BODY, Some(&second), &f.cancel)
            .unwrap();
        assert_eq!(f.repo.job("p", "run").unwrap(), second); // no implicit checkpoint, ACK or manager completion
        assert_eq!(f.repo.project("p").unwrap().state, "pending_delete");
    }

    #[test]
    fn roles_are_bounded_but_protected_body_semantics_and_authority_are_not_invented() {
        let f = Fixture::ready();
        let control = Publication {
            format: "scope",
            ..plan("control")
        };
        assert!(f
            .service
            .publish(&control, &vec![0; 65537], None, &f.cancel)
            .is_err());
        assert!(f.repo.artifact("p", "control").is_err());
        assert_eq!(f.count(), 0);
        let not_json = b"not a valid scope document";
        f.service
            .publish(&control, not_json, None, &f.cancel)
            .unwrap(); // caller's future typed-validation boundary
        assert_eq!(
            f.service
                .read("p", "control", &f.cancel)
                .unwrap()
                .as_slice(),
            not_json
        );
        for error in [
            Error::Cancelled,
            Error::Locked,
            Error::UnsupportedKeyVersion,
            Error::Missing,
            Error::Binding,
            Error::Body,
            Error::Incomplete,
            Error::Metadata,
            Error::Blob,
            Error::State,
        ] {
            assert!(error.to_string().starts_with("FW_SERVICE_"));
            assert_eq!(format!("{error:?}"), error.to_string());
        }
    }
}
