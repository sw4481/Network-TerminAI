use super::*;

#[test]
fn custom_notify_requires_explicit_consent_and_managed_prefix_is_exact() {
    let custom = vec![
        "/custom/program".to_string(),
        "".into(),
        "a b".into(),
        "λ".into(),
    ];
    let prefix = vec![
        "/runtime/python".into(),
        "-I".into(),
        "/app/codex-notify-chain.py".into(),
        "--".into(),
    ];
    let mut doc = toml::Table::new();
    doc.insert(
        "notify".into(),
        toml::Value::Array(custom.iter().cloned().map(toml::Value::String).collect()),
    );
    assert!(
        merged_companion_config(Some(&toml::to_string(&doc).unwrap()), &prefix)
            .unwrap()
            .is_none()
    );
    assert_eq!(chain_notify(&doc, &prefix).unwrap(), None);
    doc.insert(
        "notify".into(),
        toml::Value::Array(
            prefix
                .iter()
                .chain(&custom)
                .cloned()
                .map(toml::Value::String)
                .collect(),
        ),
    );
    assert_eq!(chain_notify(&doc, &prefix).unwrap(), Some(custom.clone()));
    let mut changed_runtime = prefix.clone();
    changed_runtime[0] = "/other/python".into();
    assert_eq!(chain_notify(&doc, &changed_runtime).unwrap(), Some(custom));
    let mut wrong = prefix.clone();
    wrong[2] = "/other/codex-notify-chain.py".into();
    assert_eq!(chain_notify(&doc, &wrong).unwrap(), None);
    doc["notify"].as_array_mut().unwrap().truncate(prefix.len());
    assert!(chain_notify(&doc, &prefix).is_err());
}

#[cfg(unix)]
#[test]
fn opt_in_install_and_normal_refresh_preserve_config_and_original_argv() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("app");
    let config = root.path().join("config.toml");
    let python = std::path::Path::new("/usr/bin/python3");
    let before = "# retain custom command\nnotify = [\"/custom/program\", \"\", \"space arg\", \"λ\"]\nmodel = \"example\"\n";
    std::fs::write(&config, before).unwrap();
    assert_eq!(
        install_companion_at(1, "test-token", "first", false, python, &dir, &config).unwrap(),
        InstallOutcome::AlreadyConfigured
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap(), before);
    assert!(!dir.exists());
    assert_eq!(
        install_companion_at(1, "test-token", "first", true, python, &dir, &config).unwrap(),
        InstallOutcome::Installed
    );
    let installed = std::fs::read_to_string(&config).unwrap();
    let doc: toml::Table = toml::from_str(&installed).unwrap();
    let args = doc["notify"].as_array().unwrap();
    assert_eq!(
        args[4..]
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect::<Vec<_>>(),
        ["/custom/program", "", "space arg", "λ"]
    );
    assert_eq!(doc["model"].as_str(), Some("example"));
    let asset = dir.join("codex-notify-chain.py");
    assert_eq!(
        std::fs::metadata(&asset).unwrap().permissions().mode() & 0o777,
        0o600
    );
    install_companion_at(2, "rotated-token", "rotated", false, python, &dir, &config).unwrap();
    assert_eq!(std::fs::read_to_string(&config).unwrap(), installed);
    let source = std::fs::read_to_string(asset).unwrap();
    assert!(source.contains("rotated-token"));
    assert!(!source.contains("test-token"));
    let new_python = root.path().join("bundled-python");
    install_companion_at(
        3,
        "new-token",
        "new-epoch",
        false,
        &new_python,
        &dir,
        &config,
    )
    .unwrap();
    let migrated = std::fs::read_to_string(&config).unwrap();
    let doc: toml::Table = toml::from_str(&migrated).unwrap();
    assert_eq!(doc["notify"][0].as_str(), new_python.to_str());
    assert_eq!(doc["notify"].as_array().unwrap()[4..], args[4..]);
    let asset = std::fs::read_to_string(dir.join("codex-notify-chain.py")).unwrap();
    assert!(asset.contains("new-epoch"));
    install_companion_at(
        4,
        "next-token",
        "next-epoch",
        false,
        &new_python,
        &dir,
        &config,
    )
    .unwrap();
    assert_eq!(std::fs::read_to_string(&config).unwrap(), migrated);
}

#[cfg(unix)]
#[test]
fn generated_chain_executes_original_even_with_bad_payload_and_rotates_epoch() {
    use std::process::Command;
    let python = std::path::Path::new("/usr/bin/python3");
    if !python.is_file() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let chain = dir.path().join("chain.py");
    let original = dir.path().join("original.py");
    let output = dir.path().join("argv.json");
    std::fs::write(&original, "import json,sys\nfrom pathlib import Path\nPath(sys.argv[1]).write_text(json.dumps(sys.argv[2:]))\nsys.exit(23)\n").unwrap();
    let args = ["", "space arg", "$(not a shell)", "λ", "not JSON"];
    for epoch in ["first", "rotated"] {
        let callback = companion_notify_argv(
            1,
            "test-token",
            epoch,
            python,
            &dir.path().join("unused.py"),
        )
        .unwrap();
        std::fs::write(&chain, chain_script(&callback).unwrap()).unwrap();
        let status = Command::new(python)
            .arg("-I")
            .arg(&chain)
            .arg("--")
            .arg(python)
            .arg(&original)
            .arg(&output)
            .args(args)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(23));
        let actual: Vec<String> =
            serde_json::from_str(&std::fs::read_to_string(&output).unwrap()).unwrap();
        assert_eq!(actual, args);
    }
}
