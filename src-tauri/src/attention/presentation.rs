//! Presenter lifecycle. The model remains the only owner of notices and revisions.
use super::AttentionSnapshot;
use crate::commands::{attention, AppState};
use tauri::{AppHandle, Manager};

// Serialize transitions and UI projection, never holding a DB/PTY guard across an await.
static TRANSITIONS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn is_current(current: &AttentionSnapshot, incoming: &AttentionSnapshot) -> bool {
    current.revision == incoming.revision
        && current.epoch == incoming.epoch
        && current.enabled == incoming.enabled
}

#[cfg(target_os = "macos")]
async fn on_main_thread(
    app: &AppHandle,
    action: impl FnOnce() -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(action());
    })
    .map_err(|_| "Unable to dispatch attention presenter")?;
    rx.await
        .map_err(|_| "Attention presenter did not respond")?
}

async fn apply_current(app: &AppHandle, snapshot: &AttentionSnapshot) -> Result<(), String> {
    if !is_current(&app.state::<AppState>().attention.snapshot(), snapshot) {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let view = {
            let state = app.state::<AppState>();
            let db = state.db.lock();
            attention::view_state(&db, snapshot)
        };
        let projection = super::macos::Presentation {
            enabled: snapshot.enabled,
            revision: snapshot.revision,
            items: snapshot
                .notices
                .iter()
                .map(|notice| super::macos::Item {
                    notice_id: notice.notice_id.clone(),
                    source_label: view
                        .source_labels
                        .get(&notice.notice_id)
                        .cloned()
                        .unwrap_or_else(|| "Source".into()),
                    status: notice.label.clone(),
                    preview: notice.preview.clone(),
                    kind: match notice.kind {
                        super::AttentionKind::Finished => "finished",
                        super::AttentionKind::NeedsInput => "needs_input",
                        super::AttentionKind::Failed => "failed",
                    }
                    .into(),
                    timestamp: notice.timestamp,
                })
                .collect(),
        };
        let app = app.clone();
        let expected = snapshot.clone();
        let dispatch_app = app.clone();
        on_main_thread(&dispatch_app, move || {
            if !is_current(&app.state::<AppState>().attention.snapshot(), &expected) {
                return Ok(());
            }
            let action_app = app.clone();
            super::macos::present(projection, move |action| {
                // AppKit invokes actions on main; keep explicit focus handoff on that thread.
                let result = match action {
                    super::macos::Action::Activate(id) => {
                        attention::activate_notice(&action_app, &id)
                    }
                    super::macos::Action::Dismiss(id) => {
                        attention::dismiss_notice(&action_app, &id).map(|_| ())
                    }
                };
                if result.is_err() {
                    log::warn!("Unable to perform attention action");
                }
            })
            .map_err(|_| "Unable to update attention presenter".into())
        })
        .await
    }
    #[cfg(target_os = "windows")]
    {
        // This runs on the async runtime, not a synchronous WebView2 event handler.
        if snapshot.enabled {
            super::windows::refresh_geometry(app, snapshot.notices.len())
                .map_err(|_| "Unable to size attention presenter".to_string())?;
            super::windows::ensure_window(app)
        } else {
            super::windows::destroy(app)
        }
        .map_err(|_| "Unable to update attention presenter".into())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if snapshot.enabled {
            Err("Attention companion is unavailable on this platform".into())
        } else {
            Ok(())
        }
    }
}

async fn close(app: &AppHandle) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        on_main_thread(app, || {
            super::macos::destroy().map_err(|_| "Unable to close attention presenter".into())
        })
        .await
    }
    #[cfg(target_os = "windows")]
    {
        super::windows::destroy(app).map_err(|_| "Unable to close attention presenter".into())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = app;
        Ok(())
    }
}

/// Server startup may race a toggle; refresh under the same transition gate using the latest epoch.
pub(crate) fn refresh_hook_assets(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let _transition = TRANSITIONS.lock().await;
        refresh_hooks_now(&app);
    });
}

/// Rotate only app-managed hook assets. Unsupported optional adapters do not disable other sources.
fn refresh_hooks_now(app: &AppHandle) {
    let state = app.state::<AppState>();
    let snapshot = state.attention.snapshot();
    if !snapshot.enabled {
        return;
    }
    let connection = state
        .agent_hook_connection
        .lock()
        .as_ref()
        .map(|info| (info.port, info.token.clone()));
    let Some((port, token)) = connection else {
        return;
    };
    if crate::claude_hooks::install_with_companion_preview(
        port,
        &token,
        &snapshot.epoch,
        snapshot.response_previews_enabled,
    )
    .is_err()
    {
        log::warn!("Attention coding hook adapter is unavailable");
    }
    if crate::codex_hooks::install_with_companion_preview(
        port,
        &token,
        &snapshot.epoch,
        snapshot.response_previews_enabled,
    )
    .is_err()
    {
        log::warn!("Attention coding hook adapter is unavailable");
    }
}

fn sync_menu(app: &AppHandle, enabled: bool) {
    let Some(menu) = app.menu() else {
        return;
    };
    let Ok(items) = menu.items() else {
        log::warn!("Unable to update attention menu");
        return;
    };
    for entry in items {
        if let Some(tauri::menu::MenuItemKind::Check(item)) = entry
            .as_submenu()
            .and_then(|submenu| submenu.get("attention_enabled"))
        {
            if item.set_checked(enabled).is_err() {
                log::warn!("Unable to update attention menu");
            }
            return;
        }
    }
}

// Fail closed even if compensation persistence fails; report that failure without private fields.
async fn force_off(app: &AppHandle) -> AttentionSnapshot {
    let snapshot = {
        let state = app.state::<AppState>();
        let db = state.db.lock();
        if attention::write_enabled_preference(&db, false).is_err() {
            log::warn!("Unable to recover attention preference");
        }
        state.attention.set_enabled(false)
    };
    attention::clear_subscription(app);
    super::monitor::clear_streams(&app.state::<AppState>());
    if close(app).await.is_err() {
        log::warn!("Unable to close attention presenter");
    }
    sync_menu(app, false);
    snapshot
}

pub(crate) async fn apply(app: &AppHandle, snapshot: &AttentionSnapshot) -> Result<(), String> {
    let _transition = TRANSITIONS.lock().await;
    if let Err(error) = apply_current(app, snapshot).await {
        let off = force_off(app).await;
        attention::broadcast_snapshot(app, &off);
        return Err(error);
    }
    Ok(())
}

pub(crate) async fn set_enabled(
    app: &AppHandle,
    enabled: bool,
) -> Result<AttentionSnapshot, String> {
    let _transition = TRANSITIONS.lock().await;
    let (previous, snapshot) = {
        let state = app.state::<AppState>();
        let db = state.db.lock();
        let previous = state.attention.snapshot();
        let snapshot = attention::persist_enabled(&db, &state.attention, enabled)?;
        (previous, snapshot)
    };
    if !enabled {
        attention::clear_subscription(app);
        super::monitor::clear_streams(&app.state::<AppState>());
    }
    if apply_current(app, &snapshot).await.is_err() {
        let rollback = {
            let state = app.state::<AppState>();
            let db = state.db.lock();
            // A failed idempotent enable must go off: retrying its equal revision can be
            // rejected by the native watermark without actually recreating the presenter.
            attention::persist_enabled(&db, &state.attention, previous.enabled && !enabled)
        };
        let recovered = if let Ok(rollback) = rollback {
            if apply_current(app, &rollback).await.is_ok() {
                rollback
            } else {
                force_off(app).await
            }
        } else {
            force_off(app).await
        };
        if !recovered.enabled {
            attention::clear_subscription(app);
            super::monitor::clear_streams(&app.state::<AppState>());
            if close(app).await.is_err() {
                log::warn!("Unable to close attention presenter");
            }
        }
        if recovered.enabled {
            refresh_hooks_now(app);
        }
        sync_menu(app, recovered.enabled);
        attention::broadcast_snapshot(app, &recovered);
        return Err("Unable to change attention companion state".into());
    }
    if enabled {
        refresh_hooks_now(app);
    }
    sync_menu(app, snapshot.enabled);
    if previous.revision != snapshot.revision {
        attention::broadcast_snapshot(app, &snapshot);
    }
    Ok(snapshot)
}

pub(crate) async fn set_response_previews(
    app: &AppHandle,
    enabled: bool,
) -> Result<AttentionSnapshot, String> {
    let _transition = TRANSITIONS.lock().await;
    let (result, snapshot) = {
        let state = app.state::<AppState>();
        let result =
            attention::persist_response_previews(&state.db.lock(), &state.attention, enabled);
        (result, state.attention.snapshot())
    };
    if enabled && result.is_err() {
        return result;
    }
    if apply_current(app, &snapshot).await.is_err() {
        // Never leave stale private text visible after a failed privacy transition.
        let off = force_off(app).await;
        attention::broadcast_snapshot(app, &off);
        return Err("Unable to update response preview presentation".into());
    }
    refresh_hooks_now(app);
    attention::broadcast_snapshot(app, &snapshot);
    result.map(|_| snapshot)
}

/// Read startup state after taking the gate, so a late restore cannot undo a user's disable.
pub(crate) async fn restore(app: &AppHandle) -> Result<(), String> {
    let _transition = TRANSITIONS.lock().await;
    let snapshot = app.state::<AppState>().attention.snapshot();
    if let Err(error) = apply_current(app, &snapshot).await {
        let off = force_off(app).await;
        attention::broadcast_snapshot(app, &off);
        return Err(error);
    }
    if snapshot.enabled {
        refresh_hooks_now(app);
    } else {
        attention::clear_subscription(app);
    }
    sync_menu(app, snapshot.enabled);
    Ok(())
}

pub(crate) async fn set_expanded(
    app: &AppHandle,
    expanded: bool,
    keyboard: bool,
) -> Result<(), String> {
    let _transition = TRANSITIONS.lock().await;
    if !app.state::<AppState>().attention.snapshot().enabled {
        return Err("Attention companion is disabled".into());
    }
    #[cfg(target_os = "macos")]
    {
        on_main_thread(app, move || {
            super::macos::set_expanded(expanded, keyboard)
                .map_err(|_| "Unable to change attention panel".into())
        })
        .await
    }
    #[cfg(target_os = "windows")]
    {
        super::windows::set_expanded(app, expanded, keyboard)
            .map_err(|_| "Unable to change attention panel".into())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (expanded, keyboard);
        Err("Attention companion is unavailable on this platform".into())
    }
}

pub(crate) async fn show_for_keyboard(app: &AppHandle) -> Result<(), String> {
    set_expanded(app, true, true).await
}

#[cfg(test)]
#[path = "presentation_tests.rs"]
mod tests;
