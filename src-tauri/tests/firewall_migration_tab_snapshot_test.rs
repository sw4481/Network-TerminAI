use ccie_terminal_lib::session;
use rusqlite::Connection;

#[test]
fn native_snapshot_roundtrip_preserves_metadata_only_tab_discriminator() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE tabs (id TEXT PRIMARY KEY, title TEXT NOT NULL, shell_cmd TEXT NOT NULL, cwd TEXT NOT NULL, tab_type TEXT NOT NULL DEFAULT 'terminal', created_at INTEGER NOT NULL DEFAULT 1, closed_at INTEGER);
        CREATE TABLE session_snapshots (id TEXT PRIMARY KEY, name TEXT NOT NULL, active_tab_id TEXT, created_at INTEGER NOT NULL DEFAULT 1);
        CREATE TABLE session_snapshot_tabs (snapshot_id TEXT, tab_id TEXT, tab_order INTEGER);").unwrap();
    let terminal = session::create_tab(&db, "Shell", "/bin/sh", "/tmp/synthetic").unwrap();
    db.execute("INSERT INTO tabs (id, title, shell_cmd, cwd, tab_type) VALUES ('migration', 'Firewall Migration', '', '', 'firewall-migration')", []).unwrap();
    session::save_session_snapshot(
        &db,
        "synthetic",
        Some("migration"),
        Some(&[terminal.id.clone(), "migration".into()]),
    )
    .unwrap();
    let snapshot = session::load_session_snapshot(&db, "synthetic")
        .unwrap()
        .unwrap();
    let encoded = serde_json::to_value(&snapshot).unwrap();
    assert_eq!(encoded["tabs"][0]["tab_type"], "terminal");
    assert_eq!(encoded["tabs"][1]["tab_type"], "firewall-migration");
    assert_eq!(encoded["tabs"][1]["shell_cmd"], "");
    assert_eq!(encoded["tabs"][1]["cwd"], "");
    assert_eq!(encoded["active_tab_id"], "migration");
    let old: session::Tab = serde_json::from_value(serde_json::json!({
        "id": "legacy", "title": "Shell", "shell_cmd": "/bin/sh", "cwd": "", "created_at": 1
    }))
    .unwrap();
    assert_eq!(old.tab_type, "terminal");
}
