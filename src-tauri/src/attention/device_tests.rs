use super::*;

#[test]
fn only_known_saved_cisco_iosxe_is_eligible_metadata() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE ssh_connections(id TEXT PRIMARY KEY, vendor TEXT, platform TEXT);
        INSERT INTO ssh_connections VALUES ('xe','cisco','iosxe'),('ios','cisco','ios'),
        ('generic','cisco','generic'),('other','other','iosxe'),('null',NULL,NULL);",
    )
    .unwrap();
    assert!(saved_iosxe(&db, "xe"));
    for id in [
        "ios",
        "generic",
        "other",
        "null",
        "missing",
        "xe' OR 1=1 --",
    ] {
        assert!(!saved_iosxe(&db, id), "unexpected eligible id: {id}");
    }
    db.execute(
        "UPDATE ssh_connections SET platform='generic' WHERE id='xe'",
        [],
    )
    .unwrap();
    assert!(!saved_iosxe(&db, "xe"));
    db.execute("DELETE FROM ssh_connections WHERE id='xe'", [])
        .unwrap();
    assert!(!saved_iosxe(&db, "xe"));
}

#[test]
fn missing_or_invalid_database_fails_closed() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    assert!(!saved_iosxe(&db, "xe"));
}
