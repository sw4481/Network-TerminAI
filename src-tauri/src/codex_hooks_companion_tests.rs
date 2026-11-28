use super::*;

#[test]
fn companion_preserves_user_notify_and_keys() {
    let args = vec!["/runtime dir/python".into(), "epoch".into()];
    assert!(
        merged_companion_config(Some("notify = ['user-program']\nmodel = 'mine'"), &args)
            .unwrap()
            .is_none()
    );
    let doc: toml::Table = toml::from_str(
        &merged_companion_config(Some("model = 'mine'"), &args)
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(doc["model"].as_str(), Some("mine"));
    assert_eq!(
        doc["notify"].as_array().unwrap()[0].as_str(),
        Some("/runtime dir/python")
    );
}

#[test]
fn only_exact_managed_notify_is_eligible_for_asset_rotation() {
    let expected = vec!["/app dir/codex-notify.sh".into()];
    assert!(managed_notify_argv("notify = ['/app dir/codex-notify.sh']", &expected).unwrap());
    assert!(!managed_notify_argv("notify = ['/user/codex-notify.sh']", &expected).unwrap());
    assert!(!managed_notify_argv(
        "notify = ['/app dir/codex-notify.sh', 'user-arg']",
        &expected
    )
    .unwrap());
    let old = vec![
        "/python".into(),
        "-I".into(),
        "/helper".into(),
        "123".into(),
        "tok".into(),
        "old-epoch".into(),
        "codex".into(),
        "notify".into(),
    ];
    let mut new = old.clone();
    new[5] = "new-epoch".into();
    assert!(companion_script(&old).unwrap().contains("old-epoch"));
    assert!(!companion_script(&new).unwrap().contains("old-epoch"));
    assert!(companion_script(&new).unwrap().contains("new-epoch"));
}

#[test]
fn notify_is_direct_argv_with_captured_epoch() {
    let root = std::env::temp_dir();
    let args = companion_notify_argv(
        123,
        "token",
        "installed-epoch",
        &root.join("python dir/python"),
        &root.join("helper dir/hook.py"),
    )
    .unwrap();
    assert_eq!(args[1], "-I");
    assert_eq!(args[5], "installed-epoch");
    assert_eq!(args[6], "codex");
    assert_eq!(args[7], "notify");
}
