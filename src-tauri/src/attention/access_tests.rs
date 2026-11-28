use super::allows_custom_command;

#[test]
fn new_view_cannot_invoke_legacy_or_unknown_commands() {
    for command in [
        "pty_write",
        "vault_reveal_secret",
        "agent_approve_tool",
        "future_command",
    ] {
        assert!(
            !allows_custom_command("attention", command),
            "must deny {command}"
        );
    }
}

#[test]
fn new_view_can_only_use_its_presentation_commands() {
    for command in [
        "attention_get_state",
        "attention_activate",
        "attention_dismiss",
        "attention_set_expanded",
    ] {
        assert!(
            allows_custom_command("attention", command),
            "must allow {command}"
        );
    }
    for command in [
        "attention_publish",
        "attention_set_enabled",
        "attention_visit",
    ] {
        assert!(
            !allows_custom_command("attention", command),
            "must deny {command}"
        );
    }
}

#[test]
fn existing_application_callers_keep_their_routing() {
    for label in ["main", "editor-example", "terminal-example"] {
        assert!(allows_custom_command(label, "pty_write"));
    }
}
