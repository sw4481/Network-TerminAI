use super::*;

#[test]
fn preview_rotation_changes_only_managed_transport() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("app");
    let path = temp.path().join("config.toml");
    let python = std::path::Path::new("/synthetic/python");
    install_companion_preview_at(1, "token", "epoch", false, python, &dir, &path, false).unwrap();
    let config = std::fs::read_to_string(&path).unwrap();
    let script = dir.join(if cfg!(windows) {
        "codex-notify.py"
    } else {
        "codex-notify.sh"
    });
    assert!(!std::fs::read_to_string(&script)
        .unwrap()
        .contains("--response-previews"));
    install_companion_preview_at(1, "token", "epoch", false, python, &dir, &path, true).unwrap();
    assert!(std::fs::read_to_string(&script)
        .unwrap()
        .contains("--response-previews"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), config);
    install_companion_preview_at(1, "token", "epoch", false, python, &dir, &path, false).unwrap();
    assert!(!std::fs::read_to_string(&script)
        .unwrap()
        .contains("--response-previews"));
    let unknown = "notify = [\"/custom/notifier\"]\nmodel = \"preserve\"\n";
    std::fs::write(&path, unknown).unwrap();
    assert_eq!(
        install_companion_preview_at(1, "token", "epoch", false, python, &dir, &path, true)
            .unwrap(),
        InstallOutcome::AlreadyConfigured
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), unknown);
}
