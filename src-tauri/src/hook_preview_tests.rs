use super::*;

#[test]
fn preview_flag_is_static_and_defaults_off() {
    let python = std::path::Path::new("/synthetic/python");
    let helper = std::path::Path::new("/synthetic/helper.py");
    let off = build_hooks_settings_with_companion(1, "token", "epoch", python, helper).unwrap();
    let on = build_hooks_settings_with_companion_preview(1, "token", "epoch", python, helper, true)
        .unwrap();
    assert!(!off.to_string().contains("--response-previews"));
    for event in ["Stop", "PreToolUse", "Notification"] {
        let command = on["hooks"][event][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert!(command.ends_with("'--response-previews'"));
        assert!(command.contains(&format!("'{event}'")));
    }
}
