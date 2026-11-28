use super::*;

#[test]
fn companion_command_captures_epoch_and_quotes_every_argument() {
    if cfg!(windows) {
        return;
    }
    let v = build_hooks_settings_with_companion(
        1234,
        "tok' $()",
        "installed-epoch",
        std::path::Path::new("/runtime dir/py'thon"),
        std::path::Path::new("/helper dir/hook.py"),
    )
    .unwrap();
    let command = v["hooks"]["PermissionRequest"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    assert!(command.contains("'installed-epoch'"));
    assert!(command.contains("'tok'\\'' $()'"));
    assert!(command.contains("'/runtime dir/py'\\''thon'"));
    assert!(!command.contains("browser-control.json"));
    assert!(command.contains("'-I'"));
    for event in ["PostToolUse", "PostToolUseFailure"] {
        let command = v["hooks"][event][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert!(command.contains(&format!("'{event}'")));
        assert!(command.contains("'installed-epoch'"));
    }
}

#[test]
fn platform_quotes_are_literal() {
    assert_eq!(
        powershell_quote("C:\\space dir\\py'thon.exe $()"),
        "'C:\\space dir\\py''thon.exe $()'"
    );
    #[cfg(unix)]
    {
        let value = "path space's $() ; | & `literal`";
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("printf %s {}", shell_quote(value))])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8(output.stdout).unwrap(), value);
    }
}

#[test]
fn companion_rejects_relative_paths_and_bad_epoch() {
    assert!(build_hooks_settings_with_companion(
        1,
        "t",
        "e",
        std::path::Path::new("python"),
        std::path::Path::new("/hook")
    )
    .is_err());
}
