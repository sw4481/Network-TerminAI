use super::guarded_main_config;
use tauri::utils::config::WindowConfig;

#[test]
fn main_autocreation_is_disabled_without_losing_original_settings_or_changing_other_windows() {
    let main = WindowConfig {
        label: "main".into(),
        title: "Synthetic title".into(),
        width: 1234.0,
        height: 876.0,
        visible: false,
        decorations: false,
        create: true,
        ..Default::default()
    };
    let other = WindowConfig {
        label: "secondary".into(),
        ..Default::default()
    };
    let original = serde_json::to_value(&main).unwrap();
    let untouched_other = serde_json::to_value(&other).unwrap();
    let mut windows = vec![other, main];
    let captured = guarded_main_config(&mut windows).unwrap();
    assert_eq!(serde_json::to_value(captured).unwrap(), original);
    assert_eq!(serde_json::to_value(&windows[0]).unwrap(), untouched_other);
    let mut expected = original;
    expected["create"] = false.into();
    assert_eq!(serde_json::to_value(&windows[1]).unwrap(), expected);
}

#[cfg(all(debug_assertions, unix))]
#[test]
fn worker_metadata_rejects_missing_and_group_world_writable_code() {
    use std::os::unix::fs::PermissionsExt;
    let directory =
        std::env::temp_dir().join(format!("terminai-central-worker-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let entry = directory.join("synthetic_worker.py");
    assert!(super::trusted_migration_path(&entry).is_none());
    std::fs::write(&entry, b"# synthetic fixture; never executed\n").unwrap();
    std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(super::trusted_migration_path(&entry).is_none());
    std::fs::remove_file(&entry).unwrap();
    std::fs::remove_dir(&directory).unwrap();
}

#[test]
fn intentionally_disabled_or_missing_main_window_is_not_enabled() {
    let mut windows = vec![WindowConfig {
        label: "main".into(),
        create: false,
        ..Default::default()
    }];
    assert!(!guarded_main_config(&mut windows).unwrap().create);
    assert!(!windows[0].create);
    windows[0].label = "secondary".into();
    assert!(guarded_main_config(&mut windows).is_none());
}
