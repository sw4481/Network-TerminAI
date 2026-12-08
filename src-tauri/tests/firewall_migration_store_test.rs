//! Source-relative real implementations: offline lib and normal integration test.
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
pub mod vault {
    pub use crate::existing_aead as aead;
}
#[path = "../src/courses/artifacts.rs"]
pub mod course_artifacts;
pub mod courses {
    pub use crate::course_artifacts as artifacts;
}
#[path = "../src/firewall_migration/artifact.rs"]
pub mod artifact_codec;
pub use artifact_codec as artifact;
#[path = "../src/firewall_migration/files.rs"]
pub mod artifact_files;
#[path = "../src/firewall_migration/store.rs"]
pub mod artifact_store;
pub mod firewall_migration {
    pub use crate::artifact_codec as artifact;
    pub use crate::artifact_files as files;
    pub use crate::artifact_store as store;
}

#[cfg(test)]
mod tests {
    use super::artifact_store::*;
    use parking_lot::Mutex;
    use rusqlite::{params, Connection};
    use std::sync::Arc;

    const HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const CIPHER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    fn setup() -> (Arc<Mutex<Connection>>, Store) {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        conn.execute_batch(include_str!(
            "../migrations/V0041__vault_and_recordings.sql"
        ))
        .unwrap();
        conn.execute_batch(include_str!("../migrations/V0110__firewall_migration.sql"))
            .unwrap();
        conn.execute("INSERT INTO vault_envelopes(id,name,kdf_params_json,salt_blob) VALUES ('env','synthetic','{}',?1)", [vec![0u8;16]]).unwrap();
        let db = Arc::new(Mutex::new(conn));
        let store = Store::new(db.clone()).unwrap();
        store.create_project("p", "env", 1).unwrap();
        (db, store)
    }
    fn spec<'a>(
        project: &'a str,
        id: &'a str,
        owner: &'a str,
        kind: Owner,
        format: &'a str,
    ) -> ArtifactSpec<'a> {
        ArtifactSpec {
            project_id: project,
            id,
            owner_id: owner,
            owner_kind: kind,
            format,
            format_version: 1,
            envelope_id: "env",
            key_version: 1,
            plaintext_bytes: 3,
            plaintext_sha256: HASH,
        }
    }
    fn artifact(store: &Store, id: &str, owner: &str, kind: Owner, format: &str) {
        store
            .reserve_artifact(&spec("p", id, owner, kind, format))
            .unwrap();
        store.mark_published("p", id, CIPHER, 47).unwrap();
        store.finish_publication("p", id, CIPHER).unwrap();
    }
    fn revision(store: &Store) {
        store.reserve_owner("p", "s", Owner::Snapshot).unwrap();
        artifact(store, "source", "s", Owner::Snapshot, "source_text");
        store.record_snapshot("p", "s", "source").unwrap();
        store.reserve_owner("p", "r", Owner::Revision).unwrap();
        artifact(
            store,
            "conversion",
            "r",
            Owner::Revision,
            "conversion_revision",
        );
        store
            .append_revision("p", "r", "s", "conversion", 0)
            .unwrap();
    }
    fn checkpoint_artifact(store: &Store, id: &str) {
        let current = store.job("p", "run").unwrap();
        store
            .reserve_run_artifact(
                &current,
                &spec("p", id, "run", Owner::Run, "worker_message"),
            )
            .unwrap();
        store.mark_published("p", id, CIPHER, 47).unwrap();
        store.finish_publication("p", id, CIPHER).unwrap();
    }

    #[test]
    fn requires_foreign_keys_and_pins_exact_existing_envelope_version() {
        let bare = Arc::new(Mutex::new(Connection::open_in_memory().unwrap()));
        bare.lock()
            .execute_batch("PRAGMA foreign_keys=OFF")
            .unwrap();
        assert!(matches!(Store::new(bare), Err(Error::ForeignKeys)));
        let (db, store) = setup();
        assert!(store.create_project("q", "missing", 1).is_err());
        assert!(store.create_project("q", "env", 0).is_err());
        assert_eq!(store.envelope_references("env").unwrap(), 1);
        assert!(db
            .lock()
            .execute("DELETE FROM vault_envelopes WHERE id='env'", [])
            .is_err());
        assert!(db
            .lock()
            .execute(
                "UPDATE fw_migration_projects SET envelope_id='missing' WHERE id='p'",
                []
            )
            .is_err());
        for invalid in ["../outside", "a.b", "a b", "é", ""] {
            assert!(store.create_project(invalid, "env", 1).is_err());
        }
        assert!(store.create_project("q", "env", u32::MAX).is_err());
    }

    #[test]
    fn external_guard_query_uses_already_locked_connection_and_counts_pending_projects() {
        let (db, store) = setup();
        store.request_deletion("p").unwrap();
        let conn = db.lock();
        assert_eq!(envelope_reference_count(&conn, "env").unwrap(), 1);
        assert_eq!(envelope_reference_count(&conn, "absent").unwrap(), 0);
    }

    #[test]
    fn publication_safe_points_are_immutable_bounded_and_restart_queryable() {
        let (db, store) = setup();
        store.reserve_owner("p", "s", Owner::Snapshot).unwrap();
        store
            .reserve_artifact(&spec("p", "a", "s", Owner::Snapshot, "source_text"))
            .unwrap();
        assert_eq!(
            store.incomplete_publications("p", None).unwrap()[0].state,
            "reserved"
        );
        assert!(store.finish_publication("p", "a", CIPHER).is_err());
        assert!(store.record_snapshot("p", "s", "a").is_err());
        assert!(store.mark_published("p", "a", "bad", 47).is_err());
        assert!(store.mark_published("p", "a", CIPHER, 48).is_err());
        store.mark_published("p", "a", CIPHER, 47).unwrap();
        assert!(store.mark_published("p", "a", HASH, 47).is_err());
        let restored = Store::new(db.clone()).unwrap();
        assert_eq!(
            restored.incomplete_publications("p", None).unwrap()[0].state,
            "published"
        );
        assert!(restored.finish_publication("p", "a", HASH).is_err());
        restored.finish_publication("p", "a", CIPHER).unwrap();
        assert!(restored
            .incomplete_publications("p", None)
            .unwrap()
            .is_empty());
        assert_eq!(
            restored
                .artifact("p", "a")
                .unwrap()
                .cipher_sha256
                .as_deref(),
            Some(CIPHER)
        );
        assert!(db
            .lock()
            .execute(
                "UPDATE fw_migration_artifacts SET plaintext_sha256=?1 WHERE id='a'",
                [CIPHER]
            )
            .is_err());
        // This test creates NO blob files: metadata completion deliberately is not file proof.
    }

    #[test]
    fn cross_project_owner_key_and_artifact_references_are_rejected() {
        let (db, store) = setup();
        store.create_project("q", "env", 1).unwrap();
        store.reserve_owner("p", "s", Owner::Snapshot).unwrap();
        let bad = spec("q", "bad", "s", Owner::Snapshot, "source_text");
        assert!(store.reserve_artifact(&bad).is_err());
        let mut bad = spec("p", "bad", "s", Owner::Snapshot, "source_text");
        bad.key_version = 2;
        assert!(store.reserve_artifact(&bad).is_err());
        bad.key_version = 1;
        bad.envelope_id = "missing";
        assert!(store.reserve_artifact(&bad).is_err());
        artifact(&store, "source", "s", Owner::Snapshot, "source_text");
        assert!(store.artifact("q", "source").is_err());
        assert!(store.record_snapshot("q", "s", "source").is_err());
        assert!(db
            .lock()
            .execute(
                "UPDATE fw_migration_owners SET project_id='q' WHERE id='s'",
                []
            )
            .is_err());
    }

    #[test]
    fn revision_cas_and_approval_references_preserve_immutable_history() {
        let (db, store) = setup();
        revision(&store);
        assert_eq!(store.history("p", "r").unwrap().content_sha256, HASH);
        store.reserve_owner("p", "r2", Owner::Revision).unwrap();
        artifact(
            &store,
            "conversion2",
            "r2",
            Owner::Revision,
            "conversion_revision",
        );
        assert!(store
            .append_revision("p", "r2", "s", "conversion2", 0)
            .is_err());
        assert!(store.history("p", "r2").is_err());
        artifact(&store, "review", "r", Owner::Revision, "conversion_review");
        store
            .record_approval_reference("p", "approval", "r", "review", Action::ReviewConversion)
            .unwrap();
        assert_eq!(
            store
                .history("p", "approval")
                .unwrap()
                .subject_sha256
                .as_deref(),
            Some(HASH)
        );
        assert!(store
            .record_approval_reference("p", "wrong", "r", "review", Action::Deploy)
            .is_err());
        artifact(
            &store,
            "manifest",
            "r",
            Owner::Revision,
            "execution_manifest",
        );
        store.record_manifest("p", "m", "r", "manifest").unwrap();
        artifact(
            &store,
            "execution",
            "r",
            Owner::Revision,
            "execution_approval",
        );
        store
            .record_approval_reference("p", "stage-ref", "m", "execution", Action::Stage)
            .unwrap();
        store
            .append_revision("p", "r2", "s", "conversion2", 1)
            .unwrap();
        assert_eq!(
            store.history("p", "r2").unwrap().parent_id.as_deref(),
            Some("r")
        );
        assert_eq!(
            store
                .history("p", "approval")
                .unwrap()
                .subject_id
                .as_deref(),
            Some("r")
        );
        assert!(store
            .record_approval_reference("p", "stale", "r", "review", Action::ReviewConversion)
            .is_err());
        assert!(db
            .lock()
            .execute(
                "UPDATE fw_migration_history SET content_sha256=?1 WHERE id='r'",
                [CIPHER]
            )
            .is_err());
        assert!(db
            .lock()
            .execute("DELETE FROM fw_migration_history WHERE id='approval'", [])
            .is_err());
    }

    #[test]
    fn attempts_sequences_and_uncertain_receipts_survive_restart_and_deferred_delete() {
        let (db, store) = setup();
        revision(&store);
        assert!(store.start_attempt("p", "run", "r", u32::MAX).is_err());
        let first = store.start_attempt("p", "run", "r", 0).unwrap();
        let mut forged = first.clone();
        forged.generation += 1;
        assert!(store
            .reserve_run_artifact(
                &forged,
                &spec("p", "forged", "run", Owner::Run, "worker_message")
            )
            .is_err());
        forged = first.clone();
        forged.sequence = u32::MAX;
        assert!(store
            .checkpoint(&forged, "missing", JobState::Finished)
            .is_err());
        checkpoint_artifact(&store, "cp1");
        let first_done = store.checkpoint(&first, "cp1", JobState::Finished).unwrap();
        let second = store
            .start_attempt("p", "run", "r", first_done.attempt)
            .unwrap();
        assert!(store.checkpoint(&first, "cp1", JobState::Finished).is_err());
        assert!(store
            .checkpoint(&second, "cp1", JobState::Finished)
            .is_err());
        assert!(store
            .reserve_run_artifact(
                &first,
                &spec("p", "stale", "run", Owner::Run, "worker_message")
            )
            .is_err());
        checkpoint_artifact(&store, "cp2");
        let uncertain = store
            .checkpoint(&second, "cp2", JobState::Uncertain)
            .unwrap();
        assert!(store
            .checkpoint(&second, "cp2", JobState::Uncertain)
            .is_err());
        assert!(store
            .start_attempt("p", "run", "r", uncertain.attempt)
            .is_err());
        assert!(store
            .checkpoint(&uncertain, "cp2", JobState::Uncertain)
            .is_err());
        assert_eq!(store.job("p", "run").unwrap(), uncertain);
        let restored = Store::new(db.clone()).unwrap();
        assert_eq!(restored.job("p", "run").unwrap(), uncertain);
        let blockers = restored.request_deletion("p").unwrap();
        assert_eq!(blockers.active_or_uncertain_jobs, 1);
        assert!(restored.reserve_owner("p", "new", Owner::Snapshot).is_err());
        assert!(restored
            .checkpoint(&uncertain, "cp2", JobState::Cancelled)
            .is_err());
        checkpoint_artifact(&restored, "late-receipt");
        let retained = restored
            .checkpoint(&uncertain, "late-receipt", JobState::Uncertain)
            .unwrap();
        assert_eq!(restored.checkpoints(&retained, 0).unwrap().len(), 2);
        assert_eq!(restored.envelope_references("env").unwrap(), 1);
        assert!(db
            .lock()
            .execute("DELETE FROM fw_migration_projects WHERE id='p'", [])
            .is_err());
        assert!(db
            .lock()
            .execute("DELETE FROM fw_migration_checkpoints", [])
            .is_err());
        assert_eq!(
            db.lock()
                .query_row("SELECT count(*) FROM fw_migration_checkpoints", [], |r| r
                    .get::<_, i64>(
                    0
                ))
                .unwrap(),
            3
        );
    }

    #[test]
    fn incomplete_publication_pages_have_explicit_cursor_without_dropping_records() {
        let (_db, store) = setup();
        store.reserve_owner("p", "s", Owner::Snapshot).unwrap();
        for n in 0..130 {
            let artifact_id = format!("a{n:03}");
            store
                .reserve_artifact(&spec(
                    "p",
                    &artifact_id,
                    "s",
                    Owner::Snapshot,
                    "source_text",
                ))
                .unwrap();
        }
        let first = store.incomplete_publications("p", None).unwrap();
        assert_eq!(first.len(), 128);
        let second = store
            .incomplete_publications("p", Some(&first.last().unwrap().id))
            .unwrap();
        assert_eq!(second.len(), 2);
        assert_eq!(second[0].id, "a128");
        assert!(store
            .incomplete_publications("p", Some(&second.last().unwrap().id))
            .unwrap()
            .is_empty());
        assert!(store.incomplete_publications("missing", None).is_err());
    }

    #[test]
    fn persisted_sqlite_reopens_without_auto_resume_or_releasing_key_references() {
        let (db, store) = setup();
        revision(&store);
        let running = store.start_attempt("p", "run", "r", 0).unwrap();
        const PRIVATE: &str = "private configuration must not save";
        let mut rejected = spec("p", "rejected", "s", Owner::Snapshot, "source_text");
        rejected.plaintext_sha256 = PRIVATE;
        assert!(store.reserve_artifact(&rejected).is_err());
        checkpoint_artifact(&store, "reserved-receipt");
        assert_eq!(
            store.incomplete_jobs("p", None).unwrap(),
            vec![running.clone()]
        );
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("metadata.sqlite");
        db.lock()
            .backup(rusqlite::DatabaseName::Main, &path, None)
            .unwrap();
        drop(store);
        drop(db);
        let connection = Connection::open(&path).unwrap();
        connection.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        let restored = Store::new(Arc::new(Mutex::new(connection))).unwrap();
        assert_eq!(restored.incomplete_jobs("p", None).unwrap(), vec![running]);
        assert_eq!(restored.envelope_references("env").unwrap(), 1);
        assert_eq!(restored.project("p").unwrap().state, "active");
        assert!(restored
            .checkpoints(&restored.job("p", "run").unwrap(), 0)
            .unwrap()
            .is_empty());
        assert!(!std::fs::read(path)
            .unwrap()
            .windows(PRIVATE.len())
            .any(|w| w == PRIVATE.as_bytes()));
    }

    #[test]
    fn role_hash_and_numeric_bounds_reject_without_large_allocations_or_source_fields() {
        let (db, store) = setup();
        store.reserve_owner("p", "s", Owner::Snapshot).unwrap();
        for digest in [
            "",
            "a",
            &"A".repeat(64),
            &"a".repeat(65),
            "not a hash or private configuration",
        ] {
            let mut a = spec("p", "bad", "s", Owner::Snapshot, "source_text");
            a.plaintext_sha256 = digest;
            assert!(store.reserve_artifact(&a).is_err());
        }
        for (format, bytes) in [
            ("source_text", 256 * 1024 * 1024 - 43),
            ("scope", 65537),
            ("arbitrary", 1),
            ("source_text", u64::MAX),
        ] {
            let mut a = spec("p", "bad", "s", Owner::Snapshot, format);
            a.plaintext_bytes = bytes;
            assert!(store.reserve_artifact(&a).is_err());
        }
        let mut a = spec("p", "max", "s", Owner::Snapshot, "source_text");
        a.plaintext_bytes = 256 * 1024 * 1024 - 44;
        store.reserve_artifact(&a).unwrap();
        let columns: Vec<String> = {
            let conn = db.lock();
            let mut stmt = conn
                .prepare("SELECT name FROM pragma_table_info('fw_migration_artifacts')")
                .unwrap();
            let columns = stmt
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            columns
        };
        for forbidden in [
            "body",
            "config",
            "source",
            "label",
            "hostname",
            "answer",
            "credential",
        ] {
            assert!(!columns.iter().any(|column| column == forbidden));
        }
        for error in [
            Error::Input,
            Error::ForeignKeys,
            Error::Missing,
            Error::Conflict,
            Error::Ownership,
            Error::State,
            Error::Database,
        ] {
            assert!(error.to_string().starts_with("FW_STATE_"));
            assert_eq!(format!("{error:?}"), error.to_string());
        }
        assert_eq!(store.envelope_references("env").unwrap(), 1);
        let count: i64 = db
            .lock()
            .query_row(
                "SELECT count(*) FROM fw_migration_artifacts WHERE plaintext_bytes=?1",
                params![268435412i64],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }
}
