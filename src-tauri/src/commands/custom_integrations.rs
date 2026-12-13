//! IPC adapters and native-owned read dispatch for generated standalone agents.
use super::{
    ai::{ChatTurn, ReactEvent},
    chat_cancellation, AppState, ApprovalDecision,
};
use crate::custom_integrations::{
    import_openapi_documents, ApprovalPreview, FileHandle, ReadBinding, Record, Runtime,
    CHANGE_APPROVAL_PREFIX,
};
use parking_lot::Mutex;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tauri::{Emitter, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

pub(crate) fn runtime(state: &AppState) -> Result<Runtime, String> {
    Runtime::new(state.db.clone(), state.vault.clone())
        .map(|runtime| runtime.with_files(state.custom_integration_files.clone()))
}

fn file_caller(window: &WebviewWindow) -> Result<(), String> {
    // The main window has the native first-party navigation lock. Remote browser
    // windows and auxiliary webviews cannot stage files or retrieve response bytes.
    if window.label() != "main" {
        return Err("Integration files are available only in the main application window".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn custom_integrations_select_file(
    window: WebviewWindow,
    state: State<'_, AppState>,
    integration_id: String,
) -> Result<Option<FileHandle>, String> {
    file_caller(&window)?;
    let runtime = runtime(&state)?;
    runtime.list_files(&integration_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        file_caller(&window)?;
        let selected = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Attach integration file (up to 256 KiB)")
            .blocking_pick_file();
        let Some(selected) = selected else {
            return Ok(None);
        };
        file_caller(&window)?;
        let path = selected
            .into_path()
            .map_err(|_| "Select a local regular file".to_string())?;
        runtime
            .stage_selected_file(&integration_id, &path)
            .map(Some)
    })
    .await
    .map_err(|_| "Native file selection did not complete; select the file again".to_string())?
}

#[tauri::command]
pub fn custom_integrations_list_files(
    window: WebviewWindow,
    state: State<'_, AppState>,
    integration_id: String,
) -> Result<Vec<FileHandle>, String> {
    file_caller(&window)?;
    runtime(&state)?.list_files(&integration_id)
}

#[tauri::command]
pub fn custom_integrations_remove_file(
    window: WebviewWindow,
    state: State<'_, AppState>,
    integration_id: String,
    handle_id: String,
) -> Result<(), String> {
    file_caller(&window)?;
    runtime(&state)?.remove_file(&integration_id, &handle_id)
}

#[tauri::command]
pub fn custom_integrations_response_content(
    window: WebviewWindow,
    state: State<'_, AppState>,
    integration_id: String,
    handle_id: String,
) -> Result<Value, String> {
    file_caller(&window)?;
    runtime(&state)?.response_content(&integration_id, &handle_id)
}

pub(crate) fn requires_native(state: &AppState, agent_id: &str) -> Result<bool, String> {
    if agent_id.starts_with(crate::custom_integrations::ID_PREFIX) {
        return Ok(true);
    }
    Ok(agent_id == "network-architect"
        && runtime(state)?
            .list()?
            .iter()
            .any(|record| record.enabled && record.architect_enabled))
}

#[tauri::command]
pub fn custom_integrations_list(state: State<'_, AppState>) -> Result<Vec<Record>, String> {
    crate::custom_integrations::builder::list(&state)
}

#[tauri::command]
pub fn custom_integrations_import(documents: Vec<Value>) -> Result<Value, String> {
    let definition = import_openapi_documents(&documents)?;
    let count = definition["operations"].as_array().map_or(0, Vec::len);
    let unsupported = definition["coverage"]["unsupported_operations"]
        .as_u64()
        .unwrap_or(0);
    let coverage = if definition["coverage"]["complete"] == true {
        "Complete supplied-source inventory"
    } else {
        "INCOMPLETE supplied-source inventory; inspect diagnostics"
    };
    Ok(
        json!({"reply": format!("{coverage}: {count} documented operations, {unsupported} unsupported. No model or product API calls were made. A connection test is not full API coverage proof. Review supported reads before activation."),
        "definition": definition, "questions": []}),
    )
}

#[tauri::command]
pub async fn custom_integrations_import_public(
    state: State<'_, AppState>,
    id: Option<String>,
    job_id: Option<String>,
    documents: Vec<Value>,
) -> Result<Value, String> {
    crate::custom_integrations::builder::import_public(&state, id, job_id, documents).await
}

#[tauri::command]
pub async fn custom_integrations_build(
    state: State<'_, AppState>,
    id: Option<String>,
    job_id: Option<String>,
    message: String,
    documents: Vec<Value>,
    history: Option<Vec<Value>>,
    current: Option<Value>,
) -> Result<Value, String> {
    let _ = current; // Caller presentation state is never native catalog authority.
    crate::custom_integrations::builder::build(
        &state,
        id,
        job_id,
        message,
        documents,
        history.unwrap_or_default(),
    )
    .await
}

#[tauri::command]
pub fn custom_integrations_builder_status(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<Value, String> {
    crate::custom_integrations::builder::status(&state, &job_id, false)
}
#[tauri::command]
pub fn custom_integrations_builder_cancel(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<Value, String> {
    crate::custom_integrations::builder::status(&state, &job_id, true)
}

#[tauri::command]
pub fn custom_integrations_save(
    state: State<'_, AppState>,
    id: Option<String>,
    definition: Value,
) -> Result<Record, String> {
    runtime(&state)?.save(id, definition)
}

#[tauri::command]
pub fn custom_integrations_configure(
    state: State<'_, AppState>,
    id: String,
    values: Value,
    credentials: Value,
) -> Result<Record, String> {
    runtime(&state)?.configure(&id, values, credentials)
}

#[tauri::command]
pub fn custom_integrations_clear_credentials(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    id: String,
) -> Result<Record, String> {
    let result = runtime(&state)?.clear_credentials(&id);
    if app.emit("custom-integrations-changed", ()).is_err() {
        tracing::warn!("Could not notify agent views; refresh the picker");
    }
    result
}

#[tauri::command]
pub async fn custom_integrations_test(
    state: State<'_, AppState>,
    id: String,
) -> Result<Value, String> {
    runtime(&state)?.test_candidate(&id).await
}

#[tauri::command]
pub fn custom_integrations_activate(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    id: String,
    expected_revision: u64,
    test_receipt: String,
) -> Result<Record, String> {
    let result = runtime(&state)?.activate_checked(&id, expected_revision, &test_receipt);
    if app.emit("custom-integrations-changed", ()).is_err() {
        tracing::warn!("Could not notify agent views; refresh the picker");
    }
    result
}

#[tauri::command]
pub fn custom_integrations_set_enabled(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    id: String,
    enabled: bool,
    architect_enabled: Option<bool>,
) -> Result<Record, String> {
    let record = runtime(&state)?.set_availability(&id, enabled, architect_enabled)?;
    if app.emit("custom-integrations-changed", ()).is_err() {
        tracing::warn!("Could not notify agent views; refresh the picker");
    }
    Ok(record)
}

#[tauri::command]
pub fn custom_integrations_resolve(
    state: State<'_, AppState>,
    request_id: String,
    approved: bool,
) -> Result<(), String> {
    resolve_change(&state, &request_id, approved)
}

pub(crate) fn resolve_change(
    state: &AppState,
    request_id: &str,
    approved: bool,
) -> Result<(), String> {
    let suffix = request_id
        .strip_prefix(CHANGE_APPROVAL_PREFIX)
        .ok_or("Invalid native approval identity")?;
    uuid::Uuid::parse_str(suffix).map_err(|_| "Invalid native approval identity")?;
    let sender = state
        .pending_approvals
        .lock()
        .remove(request_id)
        .ok_or("Approval expired, cancelled or already consumed")?;
    sender
        .send(if approved {
            ApprovalDecision::Run(Value::Null)
        } else {
            ApprovalDecision::Reject
        })
        .map_err(|_| "Approval is no longer pending".to_string())
}

type ApprovalSenders =
    Arc<Mutex<std::collections::HashMap<String, tokio::sync::oneshot::Sender<ApprovalDecision>>>>;

struct PendingChange {
    id: String,
    senders: ApprovalSenders,
    events: tauri::ipc::Channel<ReactEvent>,
}
impl Drop for PendingChange {
    fn drop(&mut self) {
        self.senders.lock().remove(&self.id);
        let _ = self
            .events
            .send(ReactEvent::CustomIntegrationApprovalClosed {
                request_id: self.id.clone(),
            });
    }
}

pub(crate) async fn wait_for_change(
    state: &AppState,
    request: ApprovalPreview,
    on_event: tauri::ipc::Channel<ReactEvent>,
) -> Result<ApprovalDecision, String> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let id = request.request_id.clone();
    {
        use std::collections::hash_map::Entry;
        match state.pending_approvals.lock().entry(id.clone()) {
            Entry::Occupied(_) => return Err("Native approval identity collision".into()),
            Entry::Vacant(entry) => {
                entry.insert(sender);
            }
        }
    }
    // Drop removes pending authority on expiry, cancellation, callback failure or unwind.
    let _pending = PendingChange {
        id,
        senders: state.pending_approvals.clone(),
        events: on_event.clone(),
    };
    on_event
        .send(ReactEvent::CustomIntegrationApprovalRequest { request })
        .map_err(|_| "Approval view closed; no change was dispatched")?;
    receiver
        .await
        .map_err(|_| "Approval was cancelled; no change was dispatched".into())
}

#[derive(Default)]
struct Capture {
    requests: Vec<Value>,
    final_seen: bool,
    failed: bool,
    invalid: bool,
    disconnected: bool,
}

/// Read-only liveness outside the single-threaded sidecar RPC queue. This grants
/// no product transport or approval authority and is never included in model context.
struct RunControl {
    url: String,
    capability: String,
    closed: Arc<AtomicBool>,
    worker: tokio::task::JoinHandle<()>,
}

impl RunControl {
    async fn start(
        cancelled: Arc<AtomicBool>,
        runtime: Runtime,
        bindings: Vec<ReadBinding>,
    ) -> Result<Self, String> {
        use axum::{
            http::{HeaderMap, StatusCode},
            routing::get,
            Router,
        };
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| "Could not start native run control")?;
        let address = listener
            .local_addr()
            .map_err(|_| "Could not resolve native run control")?;
        let capability = uuid::Uuid::new_v4().to_string();
        let expected = capability.clone();
        let closed = Arc::new(AtomicBool::new(false));
        let closed_for_handler = closed.clone();
        let runtime = Arc::new(runtime);
        let bindings = Arc::new(bindings);
        let app = Router::new().route(
            "/active",
            get(move |headers: HeaderMap| {
                let expected = expected.clone();
                let closed = closed_for_handler.clone();
                let cancelled = cancelled.clone();
                let runtime = runtime.clone();
                let bindings = bindings.clone();
                async move {
                    let status = if headers
                        .get("x-run-capability")
                        .and_then(|value| value.to_str().ok())
                        != Some(expected.as_str())
                    {
                        StatusCode::FORBIDDEN
                    } else if closed.load(Ordering::Acquire)
                        || cancelled.load(Ordering::Acquire)
                        || bindings
                            .iter()
                            .any(|binding| runtime.validate_binding(binding).is_err())
                    {
                        StatusCode::GONE
                    } else {
                        StatusCode::NO_CONTENT
                    };
                    (status, [(axum::http::header::CONNECTION, "close")])
                }
            }),
        );
        let worker = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok(Self {
            url: format!("http://{address}/active"),
            capability,
            closed,
            worker,
        })
    }

    fn context(&self) -> Value {
        json!({"url":self.url,"capability":self.capability})
    }
}

impl Drop for RunControl {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        self.worker.abort();
    }
}

/// No custom-agent request reaches the legacy sandbox or its credential retrieval.
pub(crate) async fn run(
    state: &AppState,
    id: &str,
    message: String,
    history: Vec<ChatTurn>,
    tab_id: &str,
    run_id: Option<&str>,
    stream_output: bool,
    on_event: tauri::ipc::Channel<ReactEvent>,
) -> Result<(), String> {
    let tab_id = crate::validation::validate_tab_id(tab_id).map_err(|e| e.to_string())?;
    let registration =
        chat_cancellation::Registration::register(state.cancel_flags.clone(), &tab_id, run_id)?;
    let cancel = registration.flag();
    let runtime = runtime(state)?;
    let architect = id == "network-architect";
    let mut bindings = HashMap::new();
    let mut descriptors = Vec::new();
    let mut blocked_origins = HashSet::new();
    if architect {
        blocked_origins = runtime.protected_origins()?;
        let records = runtime.list()?;
        for record in &records {
            if record.enabled && record.architect_enabled {
                let binding = runtime.bind_architect(&record.id, cancel.clone())?;
                descriptors.push(runtime.descriptor(&binding)?);
                bindings.insert(record.id.clone(), binding);
            }
        }
        if bindings.is_empty() || bindings.len() > 32 || blocked_origins.len() > 256 {
            return Err("Network Architect requires 1–32 opted-in integrations and at most 256 protected origins; no legacy fallback was used".into());
        }
    } else {
        let binding = runtime.bind_with_cancel(id, cancel.clone())?;
        descriptors.push(runtime.descriptor(&binding)?);
        bindings.insert(id.to_owned(), binding);
    }
    if message.trim().is_empty()
        || message.len() > 48_000
        || history.len() > 10
        || history.iter().any(|turn| {
            !["user", "assistant"].contains(&turn.role.as_str()) || turn.content.len() > 48_000
        })
    {
        return Err("Custom-agent message/history exceeds the supported bounds".into());
    }
    let thread_id = uuid::Uuid::new_v4().to_string();
    let budget = state
        .db
        .lock()
        .query_row(
            "SELECT max_agent_steps FROM ai_config WHERE id = 1",
            [],
            |row| row.get::<_, Option<usize>>(0),
        )
        .optional()
        .map_err(|_| "Could not load the agent step budget")?
        .flatten()
        .unwrap_or(32)
        .clamp(1, 32);
    let process_guard = state
        .agent
        .supervisor()
        .process_guard()
        .map_err(|_| "Could not establish the sidecar process lifetime")?;
    for binding in bindings.values_mut() {
        binding.process_guard = Some(process_guard.clone());
    }
    let control = if architect {
        Some(
            RunControl::start(
                cancel.clone(),
                Runtime::new(state.db.clone(), state.vault.clone())?,
                bindings.values().cloned().collect(),
            )
            .await?,
        )
    } else {
        None
    };
    let mut method = if architect {
        "agent.custom_architect_start"
    } else {
        "agent.custom_integration_start"
    };
    let mut params = if architect {
        json!({"thread_id":thread_id,"integrations":descriptors,"blocked_origins":blocked_origins,
            "control":control.as_ref().map(RunControl::context),
            "message":message,"history":history,"max_steps":budget})
    } else {
        json!({"thread_id":thread_id,"integration":descriptors[0],"message":message,"history":history,"max_steps":budget})
    };
    on_event
        .send(ReactEvent::CustomIntegrationRunStarted)
        .map_err(|_| "Agent view closed; no API request was sent")?;
    let mut seen = HashSet::new();
    let result: Result<(), String> = async {
        for _ in 0..=budget {
            if cancel.load(Ordering::Acquire) {
                return Err("Custom integration run cancelled".into());
            }
            if !process_guard() {
                return Err("Sidecar process ended; pending integration authority was revoked. Earlier actions may already have completed. No automatic retry was made; inspect remote state before a new request.".into());
            }
            let capture = Arc::new(Mutex::new(Capture::default()));
            let captured = capture.clone();
            let channel = on_event.clone();
            let cancelled = cancel.clone();
            // Capture proposals only. Finish the RPC before native I/O and resume.
            let response = tokio::time::timeout(
                Duration::from_secs(600),
                state.agent.call_stream_ex(method, params, move |event| {
                    if cancelled.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    let kind = event["type"].as_str().unwrap_or("");
                    if matches!(
                        kind,
                        "custom_integration_read_request" | "custom_integration_change_request"
                    ) {
                        captured.lock().requests.push(event.clone());
                        return Ok(());
                    }
                    let mapped = match kind {
                        "thought_start" => Some(ReactEvent::ThoughtStart {
                            thought: event["thought"]
                                .as_str()
                                .unwrap_or("Inspecting catalog")
                                .into(),
                            step: event["step"].as_i64().unwrap_or(0) as i32,
                        }),
                        "tool_call" => Some(ReactEvent::ToolCall {
                            name: event["name"].as_str().unwrap_or("").into(),
                            args: event["args"].clone(),
                            blast_radius: "low".into(),
                        }),
                        "tool_result" => Some(ReactEvent::ToolResult {
                            success: event["success"].as_bool().unwrap_or(false),
                            result: event["result"].as_str().unwrap_or("").into(),
                        }),
                        "token" if stream_output => Some(ReactEvent::Token {
                            text: event["text"].as_str().unwrap_or("").into(),
                        }),
                        "token" => None,
                        "final" => {
                            captured.lock().final_seen = true;
                            Some(ReactEvent::Final {
                                response: event["response"].as_str().unwrap_or("").into(),
                            })
                        }
                        "error" => {
                            captured.lock().failed = true;
                            None
                        }
                        "done" => None,
                        _ => {
                            captured.lock().invalid = true;
                            None
                        }
                    };
                    if let Some(event) = mapped {
                        if channel.send(event).is_err() {
                            captured.lock().disconnected = true;
                        }
                    }
                    Ok(())
                }),
            )
            .await
            .map_err(|_| "Custom integration model step timed out")?;
            response.map_err(|_| {
                "Custom integration runtime failed; check the configured model/provider and retry"
            })?;
            if cancel.load(Ordering::Acquire) {
                return Err("Custom integration run cancelled".into());
            }
            let pending = {
                let mut captured = capture.lock();
                if captured.disconnected {
                    return Err("Agent view closed; no further API requests were sent".into());
                }
                if captured.failed
                    || captured.invalid
                    || captured.requests.len() > 1
                    || (captured.final_seen && !captured.requests.is_empty())
                {
                    return Err(
                        "Custom integration runtime returned an invalid or failed read step".into(),
                    );
                }
                if captured.requests.is_empty() {
                    return if captured.final_seen {
                        Ok(())
                    } else {
                        Err("Agent ended without a final answer".into())
                    };
                }
                captured.requests.pop().unwrap()
            };
            let request_id = pending["request_id"]
                .as_str()
                .ok_or("Read request has no identity")?;
            let target_id = pending["integration_id"]
                .as_str()
                .ok_or("API request has no integration identity")?;
            let binding = bindings
                .get(target_id)
                .ok_or("API request is not bound to this native turn")?;
            if pending["thread_id"] != thread_id
                || uuid::Uuid::parse_str(request_id).is_err()
                || !seen.insert(request_id.to_owned())
            {
                return Err(
                    "Read request does not belong to this native run or was already consumed"
                        .into(),
                );
            }
            if seen.len() > budget {
                return Err("Custom integration read budget reached; start a new request".into());
            }
            runtime.descriptor(binding)?;
            let operation = pending["operation_id"]
                .as_str()
                .ok_or("Missing operation ID")?;
            let dispatched = if pending["type"] == "custom_integration_change_request" {
                runtime
                    .request_change(
                        binding,
                        operation,
                        pending["arguments"].clone(),
                        Duration::from_secs(300),
                        |request| wait_for_change(state, request, on_event.clone()),
                    )
                    .await
            } else {
                runtime
                    .read(binding, operation, pending["arguments"].clone())
                    .await
            };
            let result = match dispatched {
                Ok(value) => value,
                Err(error) => json!({"ok":false,"error":error}),
            };
            if cancel.load(Ordering::Acquire) {
                return Err("Custom integration run cancelled".into());
            }
            method = "agent.custom_integration_resume";
            params = json!({"thread_id": thread_id,"request_id": request_id,"result": result});
        }
        Err("Custom integration read budget reached; start a new request".into())
    }
    .await;
    // Never respawn a different process to clean up an obsolete checkpoint.
    if process_guard() {
        let _ = tokio::time::timeout(
            Duration::from_secs(5),
            state.agent.call(
                "agent.custom_integration_cancel",
                json!({"thread_id":thread_id}),
            ),
        )
        .await;
    }
    if let Err(message) = &result {
        if !cancel.load(Ordering::Acquire) {
            let _ = on_event.send(ReactEvent::Error {
                message: message.clone(),
            });
        }
    }
    result
}
