#[cfg(unix)]
#[test]
fn core_shutdown_cancels_future_admission_without_starting_a_worker() {
    use crate::firewall_migration::facade::{Core, UNAVAILABLE};
    use std::{os::unix::fs::PermissionsExt, sync::Arc, time::Duration};

    let directory = tempfile::tempdir().unwrap();
    let connection = rusqlite::Connection::open(directory.path().join("synthetic.sqlite")).unwrap();
    for sql in [
        include_str!("../migrations/V0041__vault_and_recordings.sql"),
        include_str!("../migrations/V0110__firewall_migration.sql"),
        include_str!("../migrations/V0111__firewall_migration_bootstrap.sql"),
        include_str!("../migrations/V0112__firewall_migration_cleanup.sql"),
        include_str!("../migrations/V0113__firewall_migration_diagnostics.sql"),
    ] {
        connection.execute_batch(sql).unwrap();
    }
    let python = directory.path().join("synthetic-python");
    // Constructor metadata only: this synthetic executable must never run.
    std::fs::write(&python, b"#!/bin/sh\nexit 99\n").unwrap();
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o700)).unwrap();
    let core = Core::new_attested(
        Arc::new(parking_lot::Mutex::new(connection)),
        Arc::new(crate::vault::VaultLock::new(Duration::from_secs(60))),
        python,
    )
    .unwrap();
    assert!(core.call("list_projects", &serde_json::json!({})).is_ok());
    core.shutdown();
    assert_eq!(
        core.call("list_projects", &serde_json::json!({}))
            .unwrap_err(),
        UNAVAILABLE
    );
    core.shutdown(); // Repeated cleanup is allowed; no worker was started.
}

#[test]
fn shutdown_of_unused_managed_state_does_not_initialize_the_lazy_core() {
    let managed = crate::commands::firewall_migration::ManagedState::new(
        crate::firewall_migration::access::CallerPolicy::production(
            crate::firewall_migration::access::AssetOrigin::Tauri,
        ),
        None,
    );
    managed.shutdown();
    managed.shutdown();
}
