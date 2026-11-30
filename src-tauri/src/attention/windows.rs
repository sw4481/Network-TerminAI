//! Windows-only presenter. Call window creation from an async command/background thread:
//! Tauri 2.10's WebView2 builder can deadlock in synchronous commands/event handlers.
use parking_lot::Mutex;
use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WindowEvent,
};

#[path = "placement.rs"]
pub mod placement;
use placement::{placement_for_count, Placement, Presentation};

const LABEL: &str = "attention";
// Presentation geometry only; notices remain exclusively in the shared attention manager.
static MODE: Mutex<Presentation> = Mutex::new(Presentation::new());
static ROW_COUNT: Mutex<usize> = Mutex::new(0);

/// Presentation sizing only; called under the controller's serialized transition gate.
pub fn refresh_geometry(app: &AppHandle, count: usize) -> Result<(), String> {
    *ROW_COUNT.lock() = count;
    if let Some(window) = app.get_webview_window(LABEL) {
        let expanded = MODE.lock().expanded;
        position(app, &window, expanded)?;
    }
    Ok(())
}

fn position(app: &AppHandle, window: &WebviewWindow, expanded: bool) -> Result<(), String> {
    let monitor = app
        .primary_monitor()
        .map_err(|e| e.to_string())?
        .ok_or("Windows did not report a primary monitor")?;
    let work = monitor.work_area();
    let frame = placement_for_count(
        Placement {
            x: monitor.position().x,
            y: monitor.position().y,
            width: monitor.size().width,
            height: monitor.size().height,
        },
        Placement {
            x: work.position.x,
            y: work.position.y,
            width: work.size.width,
            height: work.size.height,
        },
        monitor.scale_factor(),
        expanded,
        *ROW_COUNT.lock(),
    )?;
    window
        .set_size(PhysicalSize::new(frame.width, frame.height))
        .map_err(|e| e.to_string())?;
    window
        .set_position(PhysicalPosition::new(frame.x, frame.y))
        .map_err(|e| e.to_string())
}

/// Create hidden; the view's private-channel snapshot hydration calls set_expanded to show.
pub fn ensure_window(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(LABEL).is_some() {
        return Ok(());
    }
    *MODE.lock() = Presentation::new();
    let builder = tauri::WebviewWindowBuilder::new(
        app,
        LABEL,
        WebviewUrl::App("index.html?view=attention".into()),
    )
    .title("Attention companion")
    .visible(false)
    .focused(false)
    .focusable(false);
    #[cfg(target_os = "windows")]
    let builder = builder.transparent(true);
    let window = builder
        .decorations(false)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .inner_size(300.0, 44.0)
        .build()
        .map_err(|e| format!("Could not create attention window: {e}"))?;
    if let Err(error) = position(app, &window, false) {
        let _ = window.destroy();
        return Err(error);
    }
    let handle = app.clone();
    window.on_window_event(move |event| match event {
        // A close request is not an application quit. destroy() bypasses this request.
        WindowEvent::CloseRequested { api, .. } => api.prevent_close(),
        WindowEvent::ScaleFactorChanged { .. } => {
            if let Some(window) = handle.get_webview_window(LABEL) {
                let expanded = MODE.lock().expanded;
                if let Err(error) = position(&handle, &window, expanded) {
                    log::warn!("Attention monitor placement failed: {error}");
                }
            }
        }
        _ => {}
    });
    Ok(())
}

/// Does not create a window: stale hydration/hover cannot resurrect a destroyed presenter.
/// The controller must reject requests while disabled and serialize presenter calls.
/// keyboard=true denotes explicit keyboard intent (including Escape with expanded=false).
pub fn set_expanded(app: &AppHandle, expanded: bool, keyboard: bool) -> Result<(), String> {
    let window = app
        .get_webview_window(LABEL)
        .ok_or("Attention window is not available")?;
    let mut next = *MODE.lock();
    let Some(update) = next.request(expanded, keyboard) else {
        *MODE.lock() = next;
        return Ok(());
    };
    position(app, &window, next.expanded)?;
    if update.release_focus {
        // Removing focusability alone does not relinquish an already-active HWND. Hide
        // first so Windows can select the previous window; re-show with NOACTIVATE below.
        window.hide().map_err(|e| e.to_string())?;
    }
    window
        .set_focusable(next.keyboard)
        .map_err(|e| e.to_string())?;
    // focused(false) uses SW_SHOWNOACTIVATE initially; nonfocusable uses WS_EX_NOACTIVATE,
    // not WS_EX_TRANSPARENT (pointer controls remain enabled). Runtime gate: WebView2/Narrator.
    window.show().map_err(|e| e.to_string())?;
    if next.keyboard {
        window.set_focus().map_err(|e| e.to_string())?;
        let view: &tauri::Webview = window.as_ref();
        view.set_focus().map_err(|e| e.to_string())?;
    }
    *MODE.lock() = next;
    if update.announce_keyboard {
        // Only announce a transition: the view's reflected true/true must not echo forever.
        crate::commands::attention::notify_keyboard(app)?;
    }
    Ok(())
}

pub fn destroy(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(LABEL) {
        window.destroy().map_err(|e| e.to_string())?;
    }
    *MODE.lock() = Presentation::new();
    Ok(())
}
