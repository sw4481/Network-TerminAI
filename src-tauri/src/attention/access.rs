//! Narrow the new, low-trust desktop view without changing existing application callers.
pub const WINDOW_LABEL: &str = "attention";

pub fn allows_custom_command(window_label: &str, command: &str) -> bool {
    window_label != WINDOW_LABEL
        || matches!(
            command,
            "attention_get_state"
                | "attention_activate"
                | "attention_dismiss"
                | "attention_set_expanded"
        )
}

#[cfg(test)]
#[path = "access_tests.rs"]
mod tests;
