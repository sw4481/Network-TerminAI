//! macOS platform-policy regressions; no tool execution or global configuration changes.
use super::*;

#[test]
fn stock_policy_rejects_current_user_ownership_accepted_by_private_workspace_policy() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = tempfile::tempdir_in(root).unwrap();
    let path = dir.path().join("say");
    std::fs::write(&path, b"current user is not root").unwrap();
    let path = path.canonicalize().unwrap();
    assert!(open_trusted(&path, false).is_ok());
    assert!(open_trusted_policy(&path, false, true).is_err());
}

#[test]
fn canonical_stock_tools_satisfy_root_only_component_policy() {
    for name in ["say", "afconvert"] {
        let path = std::path::PathBuf::from(format!("/usr/bin/{name}"));
        assert!(open_trusted_policy(&path, false, true).is_ok());
    }
}
