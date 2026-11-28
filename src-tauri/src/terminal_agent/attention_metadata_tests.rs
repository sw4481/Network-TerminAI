use super::TerminalAgentManager;

#[test]
fn saved_metadata_is_not_foreground_authorization() {
    let manager = TerminalAgentManager::default();
    assert!(!manager.has_saved_ssh_metadata("saved"));
    manager.bind_saved_ssh("saved", "connection", 42);
    assert!(manager.has_saved_ssh_metadata("saved"));
    assert!(manager.saved_ssh_binding("saved", 43).is_none());
    manager.clear_saved_ssh_binding("saved");
    assert!(!manager.has_saved_ssh_metadata("saved"));
}

#[test]
fn managed_metadata_prefilter_requires_authentication_but_not_identity_authority() {
    let manager = TerminalAgentManager::default();
    manager.begin_managed_ssh("managed", "connection", "generation", 42, "nonce");
    assert!(!manager.has_saved_ssh_metadata("managed"));
    manager
        .complete_managed_ssh("managed", "generation", 42, "nonce")
        .unwrap();
    assert!(manager.has_saved_ssh_metadata("managed"));
    assert!(manager
        .authenticated_managed_ssh("managed", "old-generation", 42)
        .is_none());
    manager.clear_managed_ssh("managed");
    assert!(!manager.has_saved_ssh_metadata("managed"));
}

#[test]
fn capture_metadata_tracks_only_active_capture() {
    let manager = TerminalAgentManager::default();
    assert!(!manager.capture_active("pty"));
    let _receiver = manager.begin_capture("pty").unwrap();
    assert!(manager.capture_active("pty"));
    manager.end_capture("pty");
    assert!(!manager.capture_active("pty"));
}
