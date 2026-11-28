use super::*;

#[test]
fn only_exact_current_model_snapshot_can_reach_presenter() {
    let manager = crate::attention::AttentionManager::new();
    let disabled = manager.snapshot();
    assert!(is_current(&disabled, &disabled));
    let enabled = manager.set_enabled(true);
    assert!(!is_current(&enabled, &disabled));
    assert!(!is_current(&disabled, &enabled));
    let mut foreign = enabled.clone();
    foreign.epoch = "foreign".into();
    assert!(!is_current(&enabled, &foreign));
    foreign = enabled.clone();
    foreign.enabled = false;
    assert!(!is_current(&enabled, &foreign));
    foreign = enabled.clone();
    foreign.revision += 1;
    assert!(!is_current(&enabled, &foreign));
}

#[test]
fn reenable_never_accepts_a_previous_enabled_interval() {
    let manager = crate::attention::AttentionManager::new();
    let first = manager.set_enabled(true);
    let off = manager.set_enabled(false);
    let second = manager.set_enabled(true);
    assert!(!is_current(&second, &first));
    assert!(!is_current(&second, &off));
    assert!(is_current(&second, &second));
    assert!(second.revision > first.revision);
}
