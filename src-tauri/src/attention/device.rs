//! Candidate-time saved-device identity gate. No focus/AI authority is granted.
use crate::commands::AppState;
#[cfg(any(target_os = "macos", target_os = "windows", test))]
use rusqlite::OptionalExtension;

/// Call on candidates (including resume), never cache a positive result across
/// output events. Metadata-only prefilters are not identity authority.
/// Unknown platforms/foreground identities fail closed.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn is_eligible(state: &AppState, backend_pty_id: &str, generation: &str) -> bool {
    let connection_id = {
        let ptys = state.ptys.lock();
        let Some(handle) = ptys.get(backend_pty_id) else {
            return false;
        };
        if !handle.is_alive() || handle.generation() != generation {
            return false;
        }
        #[cfg(target_os = "windows")]
        {
            if !handle.is_managed_ssh() {
                return false;
            }
            let Some(pid) = handle.pid() else {
                return false;
            };
            state
                .terminal_agent
                .authenticated_managed_ssh(backend_pty_id, generation, pid)
                .map(|(connection_id, _)| connection_id)
        }
        #[cfg(target_os = "macos")]
        {
            let Some((pgid, executable, _)) = handle.foreground_process_identity() else {
                return false;
            };
            if executable.rsplit('/').next() != Some("ssh") {
                return false;
            }
            state.terminal_agent.saved_ssh_binding(backend_pty_id, pgid)
        }
    };
    let Some(connection_id) = connection_id else {
        return false;
    };
    saved_iosxe(&state.db.lock(), &connection_id)
}

/// Unsupported OSes remain ineligible even if generic PTY helpers gain support.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn is_eligible(_state: &AppState, _backend_pty_id: &str, _generation: &str) -> bool {
    false
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
fn saved_iosxe(db: &rusqlite::Connection, connection_id: &str) -> bool {
    db.query_row(
        "SELECT vendor, platform FROM ssh_connections WHERE id = ?1",
        [connection_id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )
    .optional()
    .ok()
    .flatten()
    .is_some_and(|(vendor, platform)| vendor == "cisco" && platform == "iosxe")
}

#[cfg(test)]
#[path = "device_tests.rs"]
mod device_tests;
