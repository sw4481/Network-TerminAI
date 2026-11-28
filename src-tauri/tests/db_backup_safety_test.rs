use ccie_terminal_lib::db;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn backups(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .contains(".bak-")
        })
        .collect()
}

fn version(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT MAX(version) FROM refinery_schema_history",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn backup_includes_committed_wal_and_only_preupgrade_schema() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("sessions.db");
    let source = db::open_and_migrate_to(&path, 30).unwrap();
    source.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE backup_sentinel (value TEXT); INSERT INTO backup_sentinel VALUES ('SENTINEL');").unwrap();
    let schema = |conn: &Connection| -> Vec<(String, Option<String>)> {
        conn.prepare("SELECT name, sql FROM sqlite_master ORDER BY name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let history = |conn: &Connection| -> Vec<(i64, String)> {
        conn.prepare("SELECT version, checksum FROM refinery_schema_history ORDER BY version")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let old_schema = schema(&source);
    let old_history = history(&source);
    let upgraded = db::open_and_migrate(&path).unwrap();
    assert!(version(&upgraded) > 30);
    let files = backups(dir.path());
    assert_eq!(files.len(), 1);
    let backup = Connection::open(&files[0]).unwrap();
    let sentinel: String = backup
        .query_row("SELECT value FROM backup_sentinel", [], |r| r.get(0))
        .expect("committed WAL row must survive backup");
    assert_eq!(sentinel, "SENTINEL");
    assert_eq!(version(&backup), 30);
    assert_eq!(schema(&backup), old_schema);
    assert_eq!(history(&backup), old_history);
    let later_tables: i64 = backup
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name='check_bundles'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(later_tables, 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&files[0]).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn backup_creation_failure_blocks_otherwise_valid_migrations() {
    let dir = TempDir::new().unwrap();
    // Valid source basename, but appending a backup suffix exceeds NAME_MAX.
    let path = dir.path().join(format!("{}.db", "s".repeat(240)));
    let source = db::open_and_migrate_to(&path, 30).unwrap();
    let result = db::open_and_migrate(&path);
    assert!(result.is_err(), "backup failure must block migration");
    assert_eq!(version(&source), 30);
    // Prove the failure mechanism does not itself prevent migration.
    drop(source);
    assert!(version(&db::open_and_migrate_to(&path, 31).unwrap()) > 30);
}

#[test]
fn unhealthy_backup_blocks_migrations_without_logging_row_contents() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("sessions.db");
    let source = db::open_and_migrate_to(&path, 30).unwrap();
    source.execute_batch("CREATE TABLE invalid_data (value INTEGER CHECK(value > 0)); PRAGMA ignore_check_constraints=ON; INSERT INTO invalid_data VALUES (-1);").unwrap();
    let result = db::open_and_migrate(&path);
    assert!(result.is_err(), "integrity failure must block migration");
    assert_eq!(version(&source), 30);
    assert!(format!("{:#}", result.unwrap_err()).contains("integrity"));
    drop(source);
    assert_eq!(version(&db::open_and_migrate_to(&path, 31).unwrap()), 31);
}

#[test]
fn preserves_old_backups_and_creates_unique_private_snapshots() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("sessions.db");
    for i in 0..5 {
        std::fs::write(dir.path().join(format!("sessions.db.bak-{i}")), b"preserve").unwrap();
    }
    for _ in 0..2 {
        drop(db::open_and_migrate_to(&path, 30).unwrap());
        drop(db::open_and_migrate(&path).unwrap());
        std::fs::remove_file(&path).unwrap();
    }
    assert_eq!(backups(dir.path()).len(), 7);
    for i in 0..5 {
        assert_eq!(
            std::fs::read(dir.path().join(format!("sessions.db.bak-{i}"))).unwrap(),
            b"preserve"
        );
    }
}

#[cfg(unix)]
#[test]
fn directory_sync_failure_blocks_otherwise_valid_migrations() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("sessions.db");
    let source = db::open_and_migrate_to(&path, 30).unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o300)).unwrap();
    let result = db::open_and_migrate(&path);
    let unchanged = version(&source) == 30;
    // Restore access even on assertion failure so the temporary fixture is removed.
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        result.is_err(),
        "directory durability failure must block migration"
    );
    assert!(unchanged);
    assert!(format!("{:#}", result.unwrap_err()).contains("backup directory"));
    // The same directory permissions do not themselves prevent SQLite migration.
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o300)).unwrap();
    let control = db::open_and_migrate_to(&path, 31);
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(version(&control.unwrap()), 31);
}

#[test]
fn fresh_and_up_to_date_databases_do_not_create_backups() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("sessions.db");
    drop(db::open_and_migrate(&path).unwrap());
    assert!(backups(dir.path()).is_empty());
    drop(db::open_and_migrate(&path).unwrap());
    assert!(backups(dir.path()).is_empty());
}
