//! Actual leaf implementations, isolated SQLite and synthetic original inputs only.
#[path = "../src/courses/artifacts.rs"]
pub mod course_artifacts;
// Existing vault API lint; not an intake exemption or production modification.
#[allow(clippy::too_many_arguments)]
#[expect(
    dead_code,
    reason = "Isolated intake borrows vault implementation without all production consumers"
)]
#[path = "../src/vault/mod.rs"]
pub mod vault;
pub mod courses {
    pub use crate::course_artifacts as artifacts;
}
#[path = "../src/firewall_migration/artifact.rs"]
pub mod artifact;
#[path = "../src/firewall_migration/files.rs"]
pub mod files;
#[path = "../src/firewall_migration/intake.rs"]
pub mod intake;
#[path = "../src/firewall_migration/runtime_lease.rs"]
pub mod runtime_lease;
#[path = "../src/firewall_migration/service.rs"]
pub mod service;
#[path = "../src/firewall_migration/store.rs"]
pub mod store;
pub mod firewall_migration {
    pub use crate::{artifact, files, runtime_lease, service, store};
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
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
    use zeroize::Zeroizing;
    const BODY: &[u8] = b"synthetic-intake-private-SENTINEL\nconfig arbitrary unknown grammar\n";
    const ENV: &str = "native.site-prod";
    struct Fixture {
        temp: tempfile::TempDir,
        path: PathBuf,
        dbpath: PathBuf,
        db: Arc<Mutex<Connection>>,
        vault: Arc<vault::VaultLock>,
        core: intake::Intake,
    }
    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::Builder::new()
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap();
            let dbpath = temp.path().join("synthetic.db");
            let conn = Connection::open(&dbpath).unwrap();
            conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
            for sql in [
                include_str!("../migrations/V0041__vault_and_recordings.sql"),
                include_str!("../migrations/V0110__firewall_migration.sql"),
                include_str!("../migrations/V0111__firewall_migration_bootstrap.sql"),
                include_str!("../migrations/V0112__firewall_migration_cleanup.sql"),
                include_str!("../migrations/V0113__firewall_migration_diagnostics.sql"),
            ] {
                conn.execute_batch(sql).unwrap();
            }
            conn.execute("INSERT INTO vault_envelopes(id,name,kdf_params_json,salt_blob) VALUES (?1,'synthetic','{}',?2)", params![ENV, vec![0u8;16]]).unwrap();
            let db = Arc::new(Mutex::new(conn));
            let vault = Arc::new(vault::VaultLock::new(Duration::from_secs(600)));
            vault.unlock(ENV, Zeroizing::new([7; 32]), "synthetic".into());
            let lease = Arc::new(runtime_lease::Lease::acquire(&dbpath).unwrap());
            let core = intake::Intake::new(
                db.clone(),
                files::Store::new(temp.path().join("protected")).unwrap(),
                vault.clone(),
                lease,
            )
            .unwrap();
            // These are selected ORIGINAL fixture files, never production staging.
            let inputs = temp.path().join("private-inputs");
            fs::create_dir(&inputs).unwrap();
            let path = inputs.join("malicious-filename-SENTINEL\nconfig");
            fs::write(&path, BODY).unwrap();
            Self {
                temp,
                path,
                dbpath,
                db,
                vault,
                core,
            }
        }
        fn run(&self) -> Result<Option<intake::ImportedSource>, intake::Error> {
            self.core.import(
                Some(intake::SelectedSource::from_native_selection(
                    self.path.clone(),
                )),
                ENV,
                &AtomicBool::new(false),
            )
        }
        fn projects(&self) -> i64 {
            self.db
                .lock()
                .query_row("SELECT count(*) FROM fw_migration_projects", [], |r| {
                    r.get(0)
                })
                .unwrap()
        }
    }
    #[test]
    fn dismiss_has_no_persistent_effect() {
        let f = Fixture::new();
        assert!(f
            .core
            .import(None, ENV, &AtomicBool::new(false))
            .unwrap()
            .is_none());
        assert_eq!(f.projects(), 0);
    }
    #[test]
    fn success_records_actual_bytes_without_plaintext_staging() {
        let f = Fixture::new();
        let got = f.run().unwrap().unwrap();
        assert_eq!(got.sha256(), hex::encode(Sha256::digest(BODY)));
        assert_eq!(got.byte_length(), BODY.len() as u64);
        let repo = store::Store::new(f.db.clone()).unwrap();
        let p = repo.project(got.project_id()).unwrap();
        assert_eq!(p.envelope_id, ENV);
        assert_eq!(p.key_version, 1);
        assert_eq!(p.revision_no, 0);
        assert!(p.current_revision_id.is_none());
        for id in [got.project_id(), got.snapshot_id(), got.artifact_id()] {
            artifact::validate_id(id).unwrap();
        }
        assert_ne!(got.project_id(), got.snapshot_id());
        assert_ne!(got.snapshot_id(), got.artifact_id());
        for table in ["fw_migration_jobs", "fw_migration_bootstrap_attempts"] {
            assert_eq!(
                f.db.lock()
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        assert_eq!(
            repo.history(got.project_id(), got.snapshot_id())
                .unwrap()
                .artifact_id,
            got.artifact_id()
        );
        let svc = service::Service::new(
            repo,
            files::Store::new(f.temp.path().join("protected")).unwrap(),
            f.vault.clone(),
        );
        assert_eq!(
            &*svc
                .read(got.project_id(), got.artifact_id(), &AtomicBool::new(false))
                .unwrap(),
            BODY
        );
        assert_eq!(fs::read(&f.path).unwrap(), BODY);
        fn scan(p: &std::path::Path, original: &std::path::Path) {
            for e in fs::read_dir(p).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    scan(&p, original);
                } else if p != original {
                    let b = fs::read(p).unwrap();
                    for sentinel in [
                        BODY,
                        b"synthetic-intake-private-SENTINEL",
                        b"malicious-filename-SENTINEL",
                    ] {
                        assert!(!b.windows(sentinel.len()).any(|w| w == sentinel));
                    }
                }
            }
        }
        scan(f.temp.path(), &f.path);
        assert!(!format!("{got:?}").contains("SENTINEL"));
    }
    fn no_rows(f: &Fixture) {
        assert_eq!(f.projects(), 0);
        for table in [
            "fw_migration_owners",
            "fw_migration_artifacts",
            "fw_migration_history",
        ] {
            assert_eq!(
                f.db.lock()
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        assert_eq!(
            store::Store::new(f.db.clone())
                .unwrap()
                .envelope_references(ENV)
                .unwrap(),
            0
        );
        assert_eq!(
            fs::read_dir(f.temp.path().join("protected"))
                .unwrap()
                .count(),
            0
        );
    }
    #[test]
    fn invalid_originals_leave_no_rows_and_source_free_errors() {
        for bytes in [b"".as_slice(), b" \n\t", &[0xff], b"text\0secret"] {
            let f = Fixture::new();
            fs::write(&f.path, bytes).unwrap();
            let error = f.run().unwrap_err();
            assert_eq!(error, intake::Error::Text);
            assert_eq!(format!("{error:?}"), "FW_INTAKE_TEXT");
            assert!(!format!("{error}").contains("SENTINEL"));
            no_rows(&f);
        }
    }
    fn fifo(path: &std::path::Path) {
        use std::os::unix::ffi::OsStrExt;
        let p = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: live NUL-terminated fixture path, valid mode; test owns this directory.
        assert_eq!(unsafe { libc::mkfifo(p.as_ptr(), 0o600) }, 0);
    }
    #[test]
    fn nonregular_symlink_missing_and_oversize_leave_no_rows() {
        for kind in ["directory", "symlink", "fifo", "missing", "oversize"] {
            let f = Fixture::new();
            fs::remove_file(&f.path).unwrap();
            match kind {
                "directory" => fs::create_dir(&f.path).unwrap(),
                "symlink" => std::os::unix::fs::symlink(&f.dbpath, &f.path).unwrap(),
                "fifo" => fifo(&f.path),
                "oversize" => fs::File::create(&f.path)
                    .unwrap()
                    .set_len(268_435_413)
                    .unwrap(),
                _ => (),
            }
            let e = f.run().unwrap_err();
            assert_eq!(
                e,
                if kind == "oversize" {
                    intake::Error::TooLarge
                } else {
                    intake::Error::File
                }
            );
            no_rows(&f);
        }
    }
    #[test]
    fn file_replaced_with_fifo_between_metadata_and_open_does_not_hang() {
        let mut f = Fixture::new();
        let path = f.path.clone();
        f.core.hook = Some(Box::new(move |stage, _| {
            if stage == "before_open" {
                fs::remove_file(&path).unwrap();
                fifo(&path);
            }
        }));
        assert_eq!(f.run().unwrap_err(), intake::Error::File);
        no_rows(&f);
    }
    #[test]
    fn selected_original_permissions_are_not_rewritten() {
        let f = Fixture::new();
        fs::set_permissions(&f.path, fs::Permissions::from_mode(0o644)).unwrap();
        f.run().unwrap();
        assert_eq!(
            fs::metadata(&f.path).unwrap().permissions().mode() & 0o777,
            0o644
        );
    }
    #[test]
    fn exact_native_envelope_never_falls_back_to_other_unlocked_key() {
        let f = Fixture::new();
        f.vault
            .unlock("other", Zeroizing::new([8; 32]), "other".into());
        f.vault.lock(ENV);
        assert_eq!(f.run().unwrap_err(), intake::Error::Locked);
        no_rows(&f);
        // Even an in-memory unlocked ID cannot substitute for an existing Envelope FK.
        f.vault
            .unlock("not-existing", Zeroizing::new([9; 32]), "missing".into());
        let e = f
            .core
            .import(
                Some(intake::SelectedSource::from_native_selection(
                    f.path.clone(),
                )),
                "not-existing",
                &AtomicBool::new(false),
            )
            .unwrap_err();
        assert_eq!(e, intake::Error::Envelope);
        no_rows(&f);
    }
    #[test]
    fn cancellation_before_and_mid_read_leaves_no_rows() {
        for mid in [false, true] {
            let mut f = Fixture::new();
            fs::write(&f.path, vec![b'x'; 131_072]).unwrap();
            let cancel = Arc::new(AtomicBool::new(!mid));
            let c = cancel.clone();
            f.core.hook = Some(Box::new(move |stage, count| {
                if stage == "chunk" {
                    assert_eq!(count, 65_536);
                    c.store(true, Ordering::Release);
                }
            }));
            assert_eq!(
                f.core
                    .import(
                        Some(intake::SelectedSource::from_native_selection(
                            f.path.clone()
                        )),
                        ENV,
                        &cancel
                    )
                    .unwrap_err(),
                intake::Error::Cancelled
            );
            no_rows(&f);
        }
    }
    #[test]
    fn changed_length_and_mtime_are_observed_not_called_atomic() {
        for length in [false, true] {
            let mut f = Fixture::new();
            let path = f.path.clone();
            f.core.hook = Some(Box::new(move |stage, _| {
                if stage == "chunk" {
                    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
                    if length {
                        file.set_len(1).unwrap();
                    } else {
                        file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(100))
                            .unwrap();
                    }
                }
            }));
            assert_eq!(f.run().unwrap_err(), intake::Error::Changed);
            no_rows(&f);
        }
    }
    #[test]
    fn growing_original_hits_fixed_actual_byte_limit() {
        let mut f = Fixture::new();
        let path = f.path.clone();
        f.core.hook = Some(Box::new(move |stage, count| {
            if stage == "chunk" && count == BODY.len() {
                fs::OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_len(268_435_413)
                    .unwrap();
            }
        }));
        assert_eq!(f.run().unwrap_err(), intake::Error::TooLarge);
        no_rows(&f);
    }
    #[test]
    fn lock_races_after_creation_retain_references_and_known_evidence() {
        for stage_to_lock in ["created", "published"] {
            let mut f = Fixture::new();
            let vault = f.vault.clone();
            f.core.hook = Some(Box::new(move |stage, _| {
                if stage == stage_to_lock {
                    vault.lock(ENV);
                }
            }));
            assert_eq!(f.run().unwrap_err(), intake::Error::Locked);
            assert_eq!(f.projects(), 1);
            assert_eq!(
                store::Store::new(f.db.clone())
                    .unwrap()
                    .envelope_references(ENV)
                    .unwrap(),
                1
            );
            let db = f.db.lock();
            assert_eq!(
                db.query_row("SELECT count(*) FROM fw_migration_history", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
            assert_eq!(
                db.query_row("SELECT state FROM fw_migration_artifacts", [], |r| r
                    .get::<_, String>(0))
                    .unwrap(),
                if stage_to_lock == "published" {
                    "finished"
                } else {
                    "reserved"
                }
            );
            assert_eq!(fs::read(&f.path).unwrap(), BODY);
        }
    }
    #[test]
    fn post_publication_metadata_failure_retains_encrypted_evidence_on_reopen() {
        let f = Fixture::new();
        f.db.lock().execute_batch("CREATE TRIGGER intake_fail BEFORE INSERT ON fw_migration_history BEGIN SELECT RAISE(ABORT, 'private-diagnostic-SENTINEL'); END;").unwrap();
        let e = f.run().unwrap_err();
        assert_eq!(format!("{e:?}"), "FW_INTAKE_METADATA");
        assert_eq!(f.projects(), 1);
        let db = Connection::open(&f.dbpath).unwrap();
        assert_eq!(
            db.query_row("SELECT state FROM fw_migration_artifacts", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "finished"
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM fw_migration_history", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            store::Store::new(f.db.clone())
                .unwrap()
                .envelope_references(ENV)
                .unwrap(),
            1
        );
    }
    #[test]
    fn key_lock_immediately_before_create_has_no_rows() {
        let mut f = Fixture::new();
        let vault = f.vault.clone();
        f.core.hook = Some(Box::new(move |stage, _| {
            if stage == "before_create" {
                vault.lock(ENV);
            }
        }));
        assert_eq!(f.run().unwrap_err(), intake::Error::Locked);
        no_rows(&f);
    }
    #[test]
    fn real_blob_write_failure_retains_partial_metadata() {
        let mut f = Fixture::new();
        let root = f.temp.path().join("protected");
        f.core.hook = Some(Box::new(move |stage, _| {
            if stage == "created" {
                fs::set_permissions(&root, fs::Permissions::from_mode(0o500)).unwrap();
            }
        }));
        let result = f.run();
        fs::set_permissions(
            f.temp.path().join("protected"),
            fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        assert_eq!(result.unwrap_err(), intake::Error::Storage);
        assert_eq!(f.projects(), 1);
        assert_eq!(
            store::Store::new(f.db.clone())
                .unwrap()
                .envelope_references(ENV)
                .unwrap(),
            1
        );
        assert_eq!(
            f.db.lock()
                .query_row("SELECT state FROM fw_migration_artifacts", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "reserved"
        );
        assert_eq!(fs::read(&f.path).unwrap(), BODY);
    }
    #[test]
    fn lease_is_held_during_reads_publication_and_entire_core_lifetime() {
        let mut f = Fixture::new();
        let path = f.dbpath.clone();
        f.core.hook = Some(Box::new(move |_, _| {
            assert!(matches!(
                runtime_lease::Lease::acquire(&path),
                Err(runtime_lease::LeaseError::Busy)
            ));
        }));
        f.run().unwrap();
        assert!(matches!(
            runtime_lease::Lease::acquire(&f.dbpath),
            Err(runtime_lease::LeaseError::Busy)
        ));
        drop(f.core);
        assert!(runtime_lease::Lease::acquire(&f.dbpath).is_ok());
    }
}
