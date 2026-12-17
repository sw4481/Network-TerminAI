//! Actual vault implementation; synthetic schemas/data and in-memory keyring only.
#[expect(
    dead_code,
    reason = "Isolated guard borrows vault implementation without all production consumers"
)]
#[path = "../src/vault/mod.rs"]
pub mod vault;

#[cfg(test)]
mod tests {
    use super::vault::{
        keyring_ref::{canary_key, secret_key},
        KeyringStore, VaultError, VaultStore,
    };
    use parking_lot::Mutex;
    use rusqlite::{params, Connection, OpenFlags};
    use std::{collections::HashMap, sync::Arc, time::Duration};

    #[derive(Default)]
    struct SpyKeyring {
        values: Mutex<HashMap<String, Vec<u8>>>,
        deletes: Mutex<Vec<String>>,
        peer: Option<Mutex<Connection>>,
        observations: Mutex<Vec<(i64, i64, bool)>>,
        fail_cleanup: bool,
    }
    impl KeyringStore for SpyKeyring {
        fn set(&self, key: &str, value: &[u8]) -> Result<(), VaultError> {
            self.values.lock().insert(key.into(), value.into());
            Ok(())
        }
        fn get(&self, key: &str) -> Result<Vec<u8>, VaultError> {
            self.values
                .lock()
                .get(key)
                .cloned()
                .ok_or(VaultError::KeyringMissing)
        }
        fn delete(&self, key: &str) -> Result<(), VaultError> {
            self.deletes.lock().push(key.into());
            if let Some(peer) = &self.peer {
                let peer = peer
                    .try_lock()
                    .expect("keyring connection must not be recursively locked");
                let envelopes = peer
                    .query_row("SELECT count(*) FROM vault_envelopes", [], |r| r.get(0))
                    .unwrap();
                let secrets = peer
                    .query_row("SELECT count(*) FROM vault_secrets", [], |r| r.get(0))
                    .unwrap();
                let write_ok = peer
                    .execute("INSERT INTO guard_probe DEFAULT VALUES", [])
                    .is_ok();
                self.observations
                    .lock()
                    .push((envelopes, secrets, write_ok));
            }
            if self.fail_cleanup {
                return Err(VaultError::Keyring("synthetic cleanup failure".into()));
            }
            self.values
                .lock()
                .remove(key)
                .map(|_| ())
                .ok_or(VaultError::KeyringMissing)
        }
    }
    fn schema(conn: &Connection, firewall: bool) {
        conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        conn.execute_batch(include_str!(
            "../migrations/V0041__vault_and_recordings.sql"
        ))
        .unwrap();
        if firewall {
            conn.execute_batch(include_str!("../migrations/V0110__firewall_migration.sql"))
                .unwrap();
        }
    }
    fn seed(conn: &Connection, spy: &SpyKeyring, envelope_id: &str) -> Vec<String> {
        conn.execute("INSERT INTO vault_envelopes(id,name,kdf_params_json,salt_blob) VALUES (?1,'synthetic','{}',?2)",params![envelope_id,vec![0u8;16]]).unwrap();
        let keys = vec![canary_key(envelope_id), secret_key(envelope_id, "secret")];
        for (n, key) in keys.iter().enumerate() {
            conn.execute("INSERT INTO vault_secrets(id,envelope_id,kind,label,keyring_ref) VALUES (?1,?2,'password','synthetic',?3)",params![format!("s{n}"),envelope_id,key]).unwrap();
            spy.set(key, &[n as u8, 7, 9]).unwrap();
        }
        conn.execute(
            "INSERT INTO vault_sessions(id,envelope_id) VALUES ('session',?1)",
            [envelope_id],
        )
        .unwrap();
        keys
    }
    fn retained(conn: &Connection, spy: &SpyKeyring, keys: &[String]) {
        assert!(
            spy.deletes.lock().is_empty(),
            "keyring.delete ran despite rejected database deletion"
        );
        for (n, key) in keys.iter().enumerate() {
            assert_eq!(spy.get(key).unwrap(), [n as u8, 7, 9]);
        }
        assert_eq!(
            conn.query_row("SELECT count(*) FROM vault_envelopes", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            conn.query_row("SELECT count(*) FROM vault_secrets", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            2
        );
        assert_eq!(
            conn.query_row("SELECT count(*) FROM vault_sessions", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
    fn protected(state: &str, envelope_id: &str) {
        let conn = Connection::open_in_memory().unwrap();
        schema(&conn, true);
        let spy = Arc::new(SpyKeyring::default());
        let keys = seed(&conn, &spy, envelope_id);
        conn.execute("INSERT INTO fw_migration_projects(id,envelope_id,key_version,state) VALUES ('p',?1,1,?2)",params![envelope_id,state]).unwrap();
        let store = VaultStore::new(spy.clone());
        assert!(matches!(
            store.delete_envelope(&conn, envelope_id),
            Err(VaultError::Db(_))
        ));
        retained(&conn, &spy, &keys);
    }

    #[test]
    fn active_project_fk_rejects_before_any_keyring_delete() {
        protected("active", "site.prod");
    }
    #[test]
    fn pending_delete_project_still_protects_exact_native_envelope() {
        protected("pending_delete", "legacy: site.生产");
    }
    #[test]
    fn injected_sql_delete_failure_preserves_all_external_entries() {
        let conn = Connection::open_in_memory().unwrap();
        schema(&conn, true);
        let spy = Arc::new(SpyKeyring::default());
        let keys = seed(&conn, &spy, "site.prod");
        conn.execute_batch("CREATE TRIGGER reject_delete BEFORE DELETE ON vault_envelopes BEGIN SELECT RAISE(ABORT,'synthetic delete rejected'); END;").unwrap();
        assert!(matches!(
            VaultStore::new(spy.clone()).delete_envelope(&conn, "site.prod"),
            Err(VaultError::Db(_))
        ));
        retained(&conn, &spy, &keys);
    }
    #[test]
    fn foreign_keys_disabled_fails_closed_before_sql_or_keyring_mutation() {
        let conn = Connection::open_in_memory().unwrap();
        schema(&conn, true);
        let spy = Arc::new(SpyKeyring::default());
        let keys = seed(&conn, &spy, "site.prod");
        conn.execute("INSERT INTO fw_migration_projects(id,envelope_id,key_version) VALUES ('p','site.prod',1)",[]).unwrap();
        conn.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
        assert!(matches!(
            VaultStore::new(spy.clone()).delete_envelope(&conn, "site.prod"),
            Err(VaultError::InvalidInput(_))
        ));
        retained(&conn, &spy, &keys);
    }
    #[test]
    fn outer_writer_transaction_is_rejected_without_external_side_effects() {
        let conn = Connection::open_in_memory().unwrap();
        schema(&conn, true);
        let spy = Arc::new(SpyKeyring::default());
        let keys = seed(&conn, &spy, "site.prod");
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        let result = VaultStore::new(spy.clone()).delete_envelope(&conn, "site.prod");
        conn.execute_batch("ROLLBACK").unwrap();
        assert!(matches!(result, Err(VaultError::InvalidInput(_))));
        retained(&conn, &spy, &keys);
    }
    #[test]
    fn sql_delete_commits_before_cleanup_and_peer_writer_does_not_deadlock() {
        // Two connections to a uniquely owned IN-MEMORY database, not an application DB.
        let uri = format!(
            "file:fw_guard_{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4().simple()
        );
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_URI;
        let conn = Connection::open_with_flags(&uri, flags).unwrap();
        schema(&conn, true);
        conn.execute_batch("CREATE TABLE guard_probe(id INTEGER PRIMARY KEY)")
            .unwrap();
        let peer = Connection::open_with_flags(&uri, flags).unwrap();
        peer.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        peer.busy_timeout(Duration::ZERO).unwrap();
        let spy = Arc::new(SpyKeyring {
            peer: Some(Mutex::new(peer)),
            ..Default::default()
        });
        let keys = seed(&conn, &spy, "legacy: exact.生产");
        let store = VaultStore::new(spy.clone());
        let app_db = Mutex::new(conn);
        {
            // Matches commands/vault.rs: caller already holds the application's DB mutex.
            let db = app_db.lock();
            store.delete_envelope(&db, "legacy: exact.生产").unwrap();
            assert!(db.is_autocommit());
            assert_eq!(
                db.query_row("SELECT count(*) FROM vault_sessions", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        assert_eq!(*spy.observations.lock(), vec![(0, 0, true), (0, 0, true)]);
        assert_eq!(spy.deletes.lock().len(), 2);
        for key in keys {
            assert!(matches!(spy.get(&key), Err(VaultError::KeyringMissing)));
        }
    }
    #[test]
    fn legacy_schema_without_firewall_tables_still_cascades_and_cleans() {
        let conn = Connection::open_in_memory().unwrap();
        schema(&conn, false);
        let spy = Arc::new(SpyKeyring::default());
        let keys = seed(&conn, &spy, "site.prod");
        VaultStore::new(spy.clone())
            .delete_envelope(&conn, "site.prod")
            .unwrap();
        for table in ["vault_envelopes", "vault_secrets", "vault_sessions"] {
            assert_eq!(
                conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        assert_eq!(spy.deletes.lock().len(), 2);
        for key in keys {
            assert!(matches!(spy.get(&key), Err(VaultError::KeyringMissing)));
        }
    }
    #[test]
    fn cleanup_failures_remain_best_effort_after_successful_sql_delete() {
        let conn = Connection::open_in_memory().unwrap();
        schema(&conn, true);
        let spy = Arc::new(SpyKeyring {
            fail_cleanup: true,
            ..Default::default()
        });
        let keys = seed(&conn, &spy, "site.prod");
        VaultStore::new(spy.clone())
            .delete_envelope(&conn, "site.prod")
            .unwrap();
        assert_eq!(
            conn.query_row("SELECT count(*) FROM vault_envelopes", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(spy.deletes.lock().len(), 2);
        for key in keys {
            assert!(spy.get(&key).is_ok());
        } // leftovers, never stranded live references
    }
}
