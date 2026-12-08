//! Foreign native identifiers must not inherit firewall-owned identifier policy.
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
    fn setup() -> (Arc<Mutex<Connection>>, Store) {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        conn.execute_batch(include_str!(
            "../migrations/V0041__vault_and_recordings.sql"
        ))
        .unwrap();
        conn.execute_batch(include_str!("../migrations/V0110__firewall_migration.sql"))
            .unwrap();
        let conn = Arc::new(Mutex::new(conn));
        let store = Store::new(conn.clone()).unwrap();
        (conn, store)
    }
    fn envelope(conn: &Connection, envelope_id: &str, number: usize) {
        conn.execute(
            "INSERT INTO vault_envelopes(id,name,kdf_params_json,salt_blob) VALUES (?1,?2,'{}',?3)",
            params![envelope_id, format!("synthetic-{number}"), vec![0u8; 16]],
        )
        .unwrap();
    }
    fn spec<'a>(
        project_id: &'a str,
        owner_id: &'a str,
        artifact_id: &'a str,
        envelope_id: &'a str,
    ) -> ArtifactSpec<'a> {
        ArtifactSpec {
            project_id,
            id: artifact_id,
            owner_id,
            owner_kind: Owner::Snapshot,
            format: "source_text",
            format_version: 1,
            envelope_id,
            key_version: 1,
            plaintext_bytes: 0,
            plaintext_sha256: HASH,
        }
    }

    #[test]
    fn existing_native_envelope_ids_are_exact_foreign_keys_not_firewall_ids() {
        let (conn, store) = setup();
        let long = "x".repeat(257);
        for (n, foreign_id) in [
            "site.prod",
            "legacy:prod",
            "生产 库",
            " leading trailing ",
            "",
            &long,
            "quote' OR 1=1 --",
        ]
        .into_iter()
        .enumerate()
        {
            envelope(&conn.lock(), foreign_id, n);
            let project = format!("p{n}");
            let owner = format!("s{n}");
            let artifact_id = format!("a{n}");
            store.create_project(&project, foreign_id, 1).unwrap();
            assert_eq!(store.project(&project).unwrap().envelope_id, foreign_id);
            store
                .reserve_owner(&project, &owner, Owner::Snapshot)
                .unwrap();
            store
                .reserve_artifact(&spec(&project, &owner, &artifact_id, foreign_id))
                .unwrap();
            assert_eq!(
                store.artifact(&project, &artifact_id).unwrap().envelope_id,
                foreign_id
            );
            assert_eq!(store.envelope_references(foreign_id).unwrap(), 1);
            store.request_deletion(&project).unwrap();
            assert_eq!(
                envelope_reference_count(&conn.lock(), foreign_id).unwrap(),
                1
            );
            assert_eq!(store.envelope_references(foreign_id).unwrap(), 1);
        }
    }

    #[test]
    fn unknown_foreign_values_use_real_fk_and_exact_parameterized_lookup() {
        let (conn, store) = setup();
        envelope(&conn.lock(), "site.prod", 0);
        for missing in [
            "SITE.PROD",
            " site.prod ",
            "siteprod",
            "missing:foreign",
            "' OR 1=1 --",
        ] {
            assert_eq!(store.create_project("p", missing, 1), Err(Error::Conflict));
            assert_eq!(envelope_reference_count(&conn.lock(), missing).unwrap(), 0);
            assert_eq!(store.envelope_references(missing).unwrap(), 0);
            assert_eq!(store.project("p").unwrap_err(), Error::Missing);
        }
        store.create_project("p", "site.prod", 1).unwrap();
        store.reserve_owner("p", "s", Owner::Snapshot).unwrap();
        assert_eq!(
            store.reserve_artifact(&spec("p", "s", "a", "SITE.PROD")),
            Err(Error::Ownership)
        );
        assert_eq!(
            conn.lock()
                .query_row("SELECT count(*) FROM vault_envelopes", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(store.envelope_references("site.prod").unwrap(), 1);
    }

    #[test]
    fn firewall_owned_ids_remain_strict_with_foreign_dot_identifiers() {
        let (conn, store) = setup();
        envelope(&conn.lock(), "site.prod", 0);
        assert_eq!(
            store.create_project("project.dot", "site.prod", 1),
            Err(Error::Input)
        );
        store.create_project("p", "site.prod", 1).unwrap();
        assert_eq!(
            store.reserve_owner("p", "owner.dot", Owner::Snapshot),
            Err(Error::Input)
        );
        store.reserve_owner("p", "s", Owner::Snapshot).unwrap();
        assert_eq!(
            store.reserve_artifact(&spec("p", "s", "artifact.dot", "site.prod")),
            Err(Error::Input)
        );
        assert_eq!(store.project("project.dot").unwrap_err(), Error::Input);
    }
}
