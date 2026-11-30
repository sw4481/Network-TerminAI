//! Validated renderer IPC. Terminal producers publish through internal ownership checks.
use super::AppState;
use crate::attention::{
    AttentionManager, AttentionPublication, AttentionSnapshot, AttentionSource,
};
use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use std::collections::HashMap;
use tauri::ipc::{Channel, JavaScriptChannelId};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

const ENABLED_KEY: &str = "ccie_attention_companion_enabled";
const PREVIEWS_KEY: &str = "ccie_attention_response_previews";
const INVALID_SOURCE: &str = "Invalid attention source";

#[derive(Clone, Copy)]
enum CallerOperation {
    Read,
    Dismiss,
    MainOnly,
}

fn check_caller(label: &str, operation: CallerOperation) -> Result<(), String> {
    if label == "main"
        || (label == "attention"
            && matches!(operation, CallerOperation::Read | CallerOperation::Dismiss))
    {
        Ok(())
    } else {
        Err("Attention operation not permitted".into())
    }
}

/// Shared with startup. A missing/malformed preference is off; SQLite failures are not hidden.
pub(crate) fn read_enabled_preference(db: &Connection) -> Result<bool, String> {
    read_boolean_preference(db, ENABLED_KEY)
}

pub(crate) fn read_response_preview_preference(db: &Connection) -> Result<bool, String> {
    read_boolean_preference(db, PREVIEWS_KEY)
}

fn read_boolean_preference(db: &Connection, key: &str) -> Result<bool, String> {
    super::ensure_app_flags_table(db).map_err(|_| "Unable to read attention preference")?;
    let enabled: Option<bool> = db
        .query_row("SELECT value FROM app_flags WHERE key = ?1", [key], |row| {
            Ok(matches!(
                row.get_ref(0)?,
                rusqlite::types::ValueRef::Text(b"1" | b"true")
            ))
        })
        .optional()
        .map_err(|_| "Unable to read attention preference")?;
    Ok(enabled.unwrap_or(false))
}

pub(crate) fn write_enabled_preference(db: &Connection, enabled: bool) -> Result<(), String> {
    write_boolean_preference(db, ENABLED_KEY, enabled)
}

pub(crate) fn write_response_preview_preference(
    db: &Connection,
    enabled: bool,
) -> Result<(), String> {
    write_boolean_preference(db, PREVIEWS_KEY, enabled)
}

fn write_boolean_preference(db: &Connection, key: &str, enabled: bool) -> Result<(), String> {
    super::ensure_app_flags_table(db).map_err(|_| "Unable to save attention preference")?;
    db.execute("INSERT INTO app_flags(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", rusqlite::params![key, if enabled { "1" } else { "0" }])
        .map_err(|_| "Unable to save attention preference")?;
    Ok(())
}

pub(crate) fn persist_response_previews(
    db: &Connection,
    manager: &AttentionManager,
    enabled: bool,
) -> Result<AttentionSnapshot, String> {
    // An opt-out is effective for this session even when disk persistence fails.
    if !enabled {
        manager.set_response_previews_enabled(false);
    }
    write_response_preview_preference(db, enabled)?;
    Ok(manager.set_response_previews_enabled(enabled))
}

pub(crate) fn persist_enabled(
    db: &Connection,
    manager: &AttentionManager,
    enabled: bool,
) -> Result<AttentionSnapshot, String> {
    write_enabled_preference(db, enabled)?;
    Ok(manager.set_enabled(enabled))
}

fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
        Err("Invalid attention identifier".into())
    } else {
        Ok(())
    }
}

fn validate_source(source: &AttentionSource) -> Result<(), String> {
    match source {
        AttentionSource::AgentPanel { tab_id, agent_id } => {
            validate_id(tab_id)?;
            validate_id(agent_id)
        }
        AttentionSource::Terminal {
            backend_pty_id,
            pty_generation,
        } => {
            validate_id(backend_pty_id)?;
            validate_id(pty_generation)
        }
    }
}

fn validate_agent_source(db: &Connection, source: &AttentionSource) -> Result<(), String> {
    validate_source(source)?;
    let AttentionSource::AgentPanel { tab_id, .. } = source else {
        return Err(INVALID_SOURCE.into());
    };
    let exists: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM tabs WHERE id = ?1 AND closed_at IS NULL)",
            [tab_id],
            |row| row.get(0),
        )
        .map_err(|_| "Unable to validate attention source")?;
    if exists {
        Ok(())
    } else {
        Err(INVALID_SOURCE.into())
    }
}

fn validate_publication(db: &Connection, publication: &AttentionPublication) -> Result<(), String> {
    validate_agent_source(db, &publication.source)?;
    validate_id(&publication.epoch)?;
    validate_id(&publication.run_id)?;
    if let Some(id) = &publication.incident_id {
        validate_id(id)?;
    }
    Ok(())
}

#[derive(Clone, Serialize)]
pub struct AttentionViewState {
    #[serde(flatten)]
    pub snapshot: AttentionSnapshot,
    pub source_labels: HashMap<String, String>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AttentionViewUpdate {
    State { state: AttentionViewState },
    Keyboard,
}

#[derive(Clone)]
pub(crate) struct AttentionSubscription {
    id: String,
    channel: Channel<AttentionViewUpdate>,
}

fn subscription_policy(
    label: &str,
    enabled: bool,
    on_update: bool,
    subscription_id: Option<&str>,
    unsubscribe_id: Option<&str>,
) -> Result<(), String> {
    if on_update {
        if label != "attention" || !enabled || unsubscribe_id.is_some() {
            return Err("Attention subscription not permitted".into());
        }
        validate_id(subscription_id.ok_or("Attention subscription identifier required")?)?;
    } else if subscription_id.is_some() {
        return Err("Attention subscription channel required".into());
    }
    if let Some(id) = unsubscribe_id {
        if label != "attention" {
            return Err("Attention subscription not permitted".into());
        }
        validate_id(id)?;
    }
    Ok(())
}

fn register_view(
    slot: &Mutex<Option<AttentionSubscription>>,
    manager: &AttentionManager,
    label: &str,
    subscription: AttentionSubscription,
) -> Result<(), String> {
    subscription_policy(label, true, true, Some(&subscription.id), None)?;
    let old = {
        let mut slot = slot.lock();
        // Disable changes the model before clearing this slot; either ordering rejects/removes us.
        if !manager.is_enabled() {
            return Err("Attention companion is disabled".into());
        }
        slot.replace(subscription)
    };
    drop(old);
    Ok(())
}

fn unsubscribe_view(
    slot: &Mutex<Option<AttentionSubscription>>,
    label: &str,
    id: &str,
) -> Result<(), String> {
    subscription_policy(label, false, false, None, Some(id))?;
    let old = {
        let mut slot = slot.lock();
        if slot.as_ref().is_some_and(|current| current.id == id) {
            slot.take()
        } else {
            None
        }
    };
    drop(old);
    Ok(())
}

fn clear_view(slot: &Mutex<Option<AttentionSubscription>>) {
    let old = slot.lock().take();
    drop(old);
}

pub(crate) fn clear_subscription(app: &AppHandle) {
    clear_view(&app.state::<AppState>().attention_subscription);
}

fn send_view_update(
    slot: &Mutex<Option<AttentionSubscription>>,
    update: AttentionViewUpdate,
) -> Result<(), String> {
    let subscription = slot.lock().clone();
    let Some(subscription) = subscription else {
        return Ok(());
    };
    if subscription.channel.send(update).is_err() {
        let old = {
            let mut slot = slot.lock();
            if slot.as_ref().is_some_and(|current| {
                current.id == subscription.id && current.channel.id() == subscription.channel.id()
            }) {
                slot.take()
            } else {
                None
            }
        };
        drop(old);
        return Err("Unable to update attention view".into());
    }
    Ok(())
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn notify_keyboard(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    if !state.attention.is_enabled() {
        return Err("Attention companion is disabled".into());
    }
    send_view_update(&state.attention_subscription, AttentionViewUpdate::Keyboard)
}

fn caption(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(80).collect()
}

fn source_caption(db: &Connection, source: &AttentionSource) -> String {
    let (tab_id, agent_id) = match source {
        AttentionSource::AgentPanel { tab_id, agent_id } => (tab_id, Some(agent_id)),
        AttentionSource::Terminal { backend_pty_id, .. } => (backend_pty_id, None),
    };
    let title: Option<String> = db
        .query_row(
            "SELECT title FROM tabs WHERE id = ?1 AND closed_at IS NULL",
            [tab_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let title = title
        .map(|title| caption(&title))
        .filter(|title| !title.trim().is_empty());
    match agent_id {
        Some(agent_id) => {
            let name = agent_id
                .replace(['_', '-'], " ")
                .split_whitespace()
                .map(|word| {
                    let mut chars = word.chars();
                    chars
                        .next()
                        .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>()
                .join(" ");
            caption(&format!(
                "{} · {}",
                name,
                title.as_deref().unwrap_or("Conversation")
            ))
        }
        None => title.unwrap_or_else(|| {
            caption(&format!(
                "Terminal {}",
                tab_id.chars().take(8).collect::<String>()
            ))
        }),
    }
}

pub(crate) fn view_state(db: &Connection, snapshot: &AttentionSnapshot) -> AttentionViewState {
    AttentionViewState {
        snapshot: snapshot.clone(),
        source_labels: snapshot
            .notices
            .iter()
            .map(|notice| (notice.notice_id.clone(), source_caption(db, &notice.source)))
            .collect(),
    }
}

/// One projection/dispatch seam; asynchronous presenter work never blocks a synchronous IPC handler.
pub(crate) fn broadcast_snapshot(app: &AppHandle, snapshot: &AttentionSnapshot) {
    let view = {
        let state = app.state::<AppState>();
        let db = state.db.lock();
        view_state(&db, snapshot)
    };
    if app.emit_to("main", "attention://updated", &view).is_err() {
        log::warn!("Unable to emit attention update");
    }
    if send_view_update(
        &app.state::<AppState>().attention_subscription,
        AttentionViewUpdate::State { state: view },
    )
    .is_err()
    {
        log::warn!("Unable to update attention view");
    }
    let app = app.clone();
    let snapshot = snapshot.clone();
    tauri::async_runtime::spawn(async move {
        if crate::attention::presentation::apply(&app, &snapshot)
            .await
            .is_err()
        {
            log::warn!("Unable to update attention presenter");
        }
    });
}

fn broadcast_if_changed(app: &AppHandle, previous_revision: u64, snapshot: &AttentionSnapshot) {
    if previous_revision != snapshot.revision {
        broadcast_snapshot(app, snapshot);
    }
}

// Identity comes from the backend-created window URL, never an IPC-supplied window label.
fn detached_tab_owner(label: &str, url: &tauri::Url, tab_id: &str) -> bool {
    let internal_origin = matches!(
        (url.scheme(), url.host_str(), url.port()),
        ("tauri", Some("localhost"), None)
            | ("http", Some("localhost"), Some(1420))
            | ("http" | "https", Some("tauri.localhost"), None)
    );
    if !label.starts_with("terminal-")
        || label.len() == "terminal-".len()
        || !internal_origin
        || url.path() != "/index.html"
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let (mut view, mut tab) = (false, false);
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "view" if !view && value == "terminal-detached" => view = true,
            "tab_id" if !tab && value == tab_id => tab = true,
            _ => return false,
        }
    }
    view && tab
}

fn detached_source_owner(label: &str, url: &tauri::Url, source: &AttentionSource) -> bool {
    match source {
        AttentionSource::Terminal { backend_pty_id, .. } => {
            detached_tab_owner(label, url, backend_pty_id)
        }
        AttentionSource::AgentPanel { .. } => false,
    }
}

fn detached_window(app: &AppHandle, tab_id: &str) -> Option<WebviewWindow> {
    app.webview_windows().into_values().find(|window| {
        window
            .url()
            .is_ok_and(|url| detached_tab_owner(window.label(), &url, tab_id))
    })
}

fn live_terminal(state: &AppState, source: &AttentionSource) -> bool {
    let AttentionSource::Terminal {
        backend_pty_id,
        pty_generation,
    } = source
    else {
        return false;
    };
    state
        .ptys
        .lock()
        .get(backend_pty_id)
        .is_some_and(|pty| pty.is_alive() && pty.generation() == pty_generation)
}

#[derive(Clone, Serialize)]
struct Activation<'a> {
    notice_id: &'a str,
    source: &'a AttentionSource,
}
#[derive(Clone, Serialize)]
struct ReturnToMain<'a> {
    tab_id: &'a str,
}

pub(crate) fn activate_notice(app: &AppHandle, notice_id: &str) -> Result<(), String> {
    validate_id(notice_id)?;
    let state = app.state::<AppState>();
    let notice = state
        .attention
        .lookup_notice(notice_id)
        .ok_or("Attention notice is no longer available")?;
    if !state.attention.snapshot().enabled {
        return Err("Attention companion is disabled".into());
    }
    let main = || {
        app.get_webview_window("main")
            .ok_or_else(|| "Attention owner is unavailable".to_string())
    };
    let owner = match &notice.source {
        AttentionSource::AgentPanel { tab_id, .. } => {
            validate_agent_source(&state.db.lock(), &notice.source)?;
            if let Some(detached) = detached_window(app, tab_id) {
                detached
                    .emit("attention://return-to-main", ReturnToMain { tab_id })
                    .map_err(|_| "Unable to restore attention source")?;
            }
            main()?
        }
        AttentionSource::Terminal { backend_pty_id, .. } => {
            if !live_terminal(&state, &notice.source) {
                return Err("Attention source is no longer available".into());
            }
            match detached_window(app, backend_pty_id) {
                Some(window) => window,
                None => main()?,
            }
        }
    };
    #[cfg(target_os = "macos")]
    crate::attention::macos::set_expanded(false, true)
        .map_err(|_| "Unable to release attention panel focus")?;
    owner
        .show()
        .and_then(|_| owner.unminimize())
        .and_then(|_| owner.set_focus())
        .map_err(|_| "Unable to focus attention owner")?;
    let webview: &tauri::Webview = owner.as_ref();
    webview
        .set_focus()
        .map_err(|_| "Unable to focus attention source")?;
    owner
        .emit(
            "attention://activate",
            Activation {
                notice_id,
                source: &notice.source,
            },
        )
        .map_err(|_| "Unable to activate attention source".into())
}

pub(crate) fn dismiss_notice(
    app: &AppHandle,
    notice_id: &str,
) -> Result<AttentionSnapshot, String> {
    validate_id(notice_id)?;
    let state = app.state::<AppState>();
    let revision = state.attention.snapshot().revision;
    let snapshot = state.attention.dismiss(notice_id);
    broadcast_if_changed(app, revision, &snapshot);
    Ok(snapshot)
}

#[tauri::command]
pub fn attention_get_state(
    window: WebviewWindow,
    state: State<'_, AppState>,
    on_update: Option<JavaScriptChannelId>,
    subscription_id: Option<String>,
    unsubscribe_id: Option<String>,
) -> Result<AttentionViewState, String> {
    check_caller(window.label(), CallerOperation::Read)?;
    subscription_policy(
        window.label(),
        state.attention.is_enabled(),
        on_update.is_some(),
        subscription_id.as_deref(),
        unsubscribe_id.as_deref(),
    )?;
    if let Some(id) = unsubscribe_id {
        unsubscribe_view(&state.attention_subscription, window.label(), &id)?;
    }
    if let Some(on_update) = on_update {
        let id = subscription_id.ok_or("Attention subscription identifier required")?;
        // Bind only the authenticated invoker, never a caller-selected window/channel target.
        let channel = on_update.channel_on(window.as_ref().clone());
        register_view(
            &state.attention_subscription,
            &state.attention,
            window.label(),
            AttentionSubscription { id, channel },
        )?;
    }
    // Registration precedes the initial snapshot, closing the listener/hydration gap.
    Ok(view_state(&state.db.lock(), &state.attention.snapshot()))
}

#[tauri::command]
pub async fn attention_set_enabled(
    app: AppHandle,
    window: WebviewWindow,
    enabled: bool,
) -> Result<AttentionSnapshot, String> {
    check_caller(window.label(), CallerOperation::MainOnly)?;
    crate::attention::presentation::set_enabled(&app, enabled).await
}

#[tauri::command]
pub async fn attention_set_response_previews(
    app: AppHandle,
    window: WebviewWindow,
    enabled: bool,
) -> Result<AttentionSnapshot, String> {
    check_caller(window.label(), CallerOperation::MainOnly)?;
    crate::attention::presentation::set_response_previews(&app, enabled).await
}

#[tauri::command]
pub fn attention_publish(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, AppState>,
    publication: AttentionPublication,
    response_preview: Option<String>,
) -> Result<AttentionSnapshot, String> {
    check_caller(window.label(), CallerOperation::MainOnly)?;
    let db = state.db.lock();
    validate_publication(&db, &publication)?;
    let revision = state.attention.snapshot().revision;
    let snapshot = state
        .attention
        .publish_with_preview(publication, response_preview.as_deref())
        .map_err(|_| "Attention publication rejected")?;
    drop(db);
    broadcast_if_changed(&app, revision, &snapshot);
    Ok(snapshot)
}

#[tauri::command]
pub fn attention_source_sequence(
    window: WebviewWindow,
    state: State<'_, AppState>,
    source: AttentionSource,
) -> Result<Option<u64>, String> {
    check_caller(window.label(), CallerOperation::MainOnly)?;
    let db = state.db.lock();
    validate_agent_source(&db, &source)?;
    Ok(state.attention.source_sequence(&source))
}

#[tauri::command]
pub fn attention_visit(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, AppState>,
    source: AttentionSource,
    notice_id: String,
) -> Result<AttentionSnapshot, String> {
    validate_source(&source)?;
    validate_id(&notice_id)?;
    if window.label() != "main"
        && !window
            .url()
            .is_ok_and(|url| detached_source_owner(window.label(), &url, &source))
    {
        return Err("Attention operation not permitted".into());
    }
    let revision = state.attention.snapshot().revision;
    let snapshot = match &source {
        AttentionSource::AgentPanel { .. } => {
            let db = state.db.lock();
            validate_agent_source(&db, &source)?;
            state.attention.visit_notice(&source, &notice_id)
        }
        AttentionSource::Terminal {
            backend_pty_id,
            pty_generation,
        } => {
            let ptys = state.ptys.lock();
            if !ptys
                .get(backend_pty_id)
                .is_some_and(|pty| pty.is_alive() && pty.generation() == pty_generation)
            {
                return Err("Attention source is no longer available".into());
            }
            state.attention.visit_notice(&source, &notice_id)
        }
    };
    broadcast_if_changed(&app, revision, &snapshot);
    Ok(snapshot)
}

#[tauri::command]
pub fn attention_dismiss(
    app: AppHandle,
    window: WebviewWindow,
    notice_id: String,
) -> Result<AttentionSnapshot, String> {
    check_caller(window.label(), CallerOperation::Dismiss)?;
    dismiss_notice(&app, &notice_id)
}

#[tauri::command]
pub fn attention_activate(
    app: AppHandle,
    window: WebviewWindow,
    notice_id: String,
) -> Result<(), String> {
    check_caller(window.label(), CallerOperation::Read)?;
    activate_notice(&app, &notice_id)
}

#[tauri::command]
pub async fn attention_set_expanded(
    app: AppHandle,
    window: WebviewWindow,
    expanded: bool,
    keyboard: Option<bool>,
) -> Result<(), String> {
    check_caller(window.label(), CallerOperation::Read)?;
    crate::attention::presentation::set_expanded(&app, expanded, keyboard.unwrap_or(false)).await
}

#[tauri::command]
pub fn attention_forget_tab(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, AppState>,
    tab_id: String,
) -> Result<bool, String> {
    check_caller(window.label(), CallerOperation::MainOnly)?;
    validate_id(&tab_id)?;
    if detached_window(&app, &tab_id).is_some() {
        return Ok(false);
    }
    let revision = state.attention.snapshot().revision;
    let snapshot = state.attention.remove_tab(&tab_id);
    broadcast_if_changed(&app, revision, &snapshot);
    Ok(true)
}

#[cfg(test)]
#[path = "attention_tests.rs"]
mod tests;
