#[path = "migration_path_trust.rs"]
mod trust;

#[test]
fn framework_scope_is_exactly_a_resolved_python_interpreter() {
    use std::path::Path;
    let physical = Path::new("/Library/Frameworks/Python.framework/Versions/3.12/bin/python3.12");
    assert!(trust::framework_python_target(physical));
    for excluded in [
        "/Library/Frameworks/Python.framework/Versions/3.12/bin/pip3.12",
        "/Library/Frameworks/Python.framework/Versions/3.12/lib/python3.12",
        "/Library/Frameworks/Python.framework/Versions/3.12/bin/python3.12/other",
        "/Library/Frameworks/Python.framework/Versions/3.12/bin/../bin/python3.12",
        "/tmp/sidecar/.venv/bin/python",
        "/tmp/sidecar/src/ccie_sidecar/firewall_migration/analysis_worker.py",
        "/tmp/other/python3.12",
    ] {
        assert!(
            !trust::framework_python_target(Path::new(excluded)),
            "{excluded}"
        );
    }
}

#[test]
fn only_root_owned_approved_group_write_on_physical_framework_chain() {
    let euid = 501;
    for group in [0, 80] {
        assert!(trust::trusted_metadata(0, group, 0o775, false, euid, true));
        assert!(!trust::trusted_metadata(
            0, group, 0o775, false, euid, false
        ));
    }
    for (owner, group, mode) in [
        (0, 0, 0o777),    // World writable.
        (0, 99, 0o775),   // Unapproved group.
        (502, 0, 0o755),  // Wrong owner.
        (501, 80, 0o775), // User-owned group-write is not safe.
        (501, 0, 0o757),  // User-owned world-write is not safe.
    ] {
        assert!(!trust::trusted_metadata(
            owner, group, mode, false, euid, true
        ));
    }
    assert!(trust::trusted_metadata(501, 20, 0o755, false, euid, false));
    assert!(trust::trusted_metadata(0, 99, 0o755, false, euid, false));
}

#[test]
fn symlink_owner_still_checked_and_target_not_whitelisted() {
    let euid = 501;
    assert!(trust::trusted_metadata(501, 20, 0o777, true, euid, false));
    assert!(!trust::trusted_metadata(502, 20, 0o777, true, euid, false));
    assert!(!trust::framework_python_target(std::path::Path::new(
        "/tmp/disallowed/python3.12"
    )));
    // The physical target must still satisfy the normal owner/permission checks.
    assert!(!trust::trusted_metadata(502, 80, 0o775, false, euid, true));
}
