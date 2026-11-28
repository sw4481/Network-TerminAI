use super::*;
#[cfg(unix)]
use tempfile::TempDir;

#[test]
fn explicit_memory_database_remains_supported() {
    let conn = open_and_migrate(Path::new(":memory:")).unwrap();
    let version: i64 = conn
        .query_row(
            "SELECT MAX(version) FROM refinery_schema_history",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(version > 30);
}

#[cfg(unix)]
#[test]
fn missing_source_metadata_is_not_a_fresh_database() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("sessions.db");
    let mut conn = open_and_migrate_to(&path, 30).unwrap();
    // Model the file disappearing after SQLite opened its connection.
    std::fs::remove_file(&path).unwrap();
    let result = backup_before_pending_migrations(&mut conn, &path);
    assert!(
        result.is_err(),
        "unknown source state must block migrations"
    );
}
