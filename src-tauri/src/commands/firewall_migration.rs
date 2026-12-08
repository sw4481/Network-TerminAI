//! RAW broker adapter only. Do not expose until native navigation guard and ACL review are complete.
use crate::{
    agent_bridge::AgentResponse,
    commands::AppState,
    firewall_migration::{
        access::CallerPolicy,
        facade::{self, Core},
        intake::SelectedSource,
    },
};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};
use tauri::{
    ipc::{InvokeBody, Request},
    AppHandle, Manager, WebviewWindow,
};
use tauri_plugin_dialog::DialogExt;

/// Separately managed state, not another database, VaultLock, bridge or key cache.
pub struct ManagedState {
    policy: CallerPolicy,
    attested_python: Option<PathBuf>,
    core: Mutex<Option<Arc<Core>>>,
}
impl ManagedState {
    /// NATIVE ONLY. Some(path) asserts trusted interpreter, venv/package and ancestor
    /// ownership have been attested by native packaging/development setup. A matching
    /// resolver path alone is not proof. None keeps all worker/file operations disabled.
    /// Main must install its navigation guard BEFORE registering this command.
    pub fn new(policy: CallerPolicy, attested_python: Option<PathBuf>) -> Self {
        Self {
            policy,
            attested_python,
            core: Mutex::new(None),
        }
    }
    fn core(&self, app: &AppHandle) -> Result<Arc<Core>, &'static str> {
        if !cfg!(unix) {
            return Err(facade::UNSUPPORTED);
        }
        let mut slot = self.core.lock();
        if let Some(core) = slot.as_ref() {
            return Ok(core.clone());
        }
        let python = self.attested_python.as_ref().ok_or(facade::UNAVAILABLE)?;
        if python != &PathBuf::from(crate::commands::sidecar_spawn_target().0) {
            return Err(facade::UNAVAILABLE);
        }
        let state = app.try_state::<AppState>().ok_or(facade::UNAVAILABLE)?;
        let core = Arc::new(Core::new_attested(
            state.db.clone(),
            state.vault.lock.clone(),
            python.clone(),
        )?);
        *slot = Some(core.clone());
        Ok(core)
    }
    /// Application/profile shutdown only, never a tab-close action.
    pub fn shutdown(&self) {
        if let Some(core) = self.core.lock().as_ref() {
            core.shutdown();
        }
    }
    fn authorize(&self, window: &WebviewWindow) -> Result<(), &'static str> {
        let url = window.url().map_err(|_| facade::DENIED)?;
        self.policy
            .check(facade::COMMAND, window.label(), Some(url.as_str()))
            .map_err(|_| facade::DENIED)
    }
}

/// Admission failures alone return a fixed source-free string. After key admission,
/// business failures are sealed; catastrophic task/crypto failure rejects with null,
/// never exception text, body data or a plaintext business-error fallback.
/// SDK already parsed InvokeBody::Json: this is NOT a pre-parser memory ceiling.
#[tauri::command]
pub async fn firewall_migration_call(
    app: AppHandle,
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<Value, Option<&'static str>> {
    let admitted = {
        let managed = app
            .try_state::<ManagedState>()
            .ok_or(Some(facade::DENIED))?;
        let origin = window.url().map_err(|_| Some(facade::DENIED))?;
        let body = match request.body() {
            InvokeBody::Json(value) => value,
            _ => return Err(Some(facade::INVALID)),
        };
        facade::admit(&managed.policy, window.label(), Some(origin.as_str()), body).map_err(Some)?
    };
    tauri::async_runtime::spawn_blocking(move || {
        let result=(|| {
            let managed=app.try_state::<ManagedState>().ok_or(facade::UNAVAILABLE)?;
            managed.authorize(&window)?;
            let operation=admitted.operation();let payload=admitted.payload();
            match operation {
                "capabilities"=>Ok(json!({"supported":facade::native_ready(managed.attested_python.is_some()),"platform":std::env::consts::OS,"sourceAssessmentOnly":true,"targetWritesEnabled":false,"sourceRows":facade::native_ready(managed.attested_python.is_some())})),
                "create_vault"|"unlock"=>Err("FW_MIGRATION_USE_VAULT_SETTINGS"),
                "vaults"=>{
                    let state=app.try_state::<AppState>().ok_or(facade::UNAVAILABLE)?;
                    let envelopes={let db=state.db.lock();state.vault.store.list_envelopes(&db).map_err(|_|facade::UNAVAILABLE)?};
                    if envelopes.len()>256{return Err(facade::PREVIEW);}
                    let vaults:Vec<Value>=envelopes.into_iter().map(|e|{let unlocked=state.vault.lock.is_unlocked(&e.id);json!({"id":e.id,"name":e.name,"unlocked":unlocked})}).collect();
                    Ok(json!({"vaults":vaults}))
                },
                "choose_import"=>{
                    if !cfg!(unix){return Err(facade::UNSUPPORTED);}
                    if !facade::native_ready(managed.attested_python.is_some()){return Err(facade::UNAVAILABLE);}
                    let envelope=payload["envelopeId"].as_str().filter(|s|!s.is_empty()&&s.len()<=128).ok_or(facade::INVALID)?;
                    let state=app.try_state::<AppState>().ok_or(facade::UNAVAILABLE)?;
                    // Check native envelope metadata and SAME lock before displaying a chooser.
                    let exists={let db=state.db.lock();state.vault.store.get_envelope(&db,envelope).is_ok()};
                    if !exists||!state.vault.lock.is_unlocked(envelope){return Err(facade::LOCKED);}
                    let choice=app.dialog().file().set_parent(&window).set_title("Import firewall configuration").blocking_pick_file();
                    // No source/file operation, feature directory or project row on dismissal.
                    let Some(choice)=choice else{return Ok(json!({"dismissed":true}));};
                    let current=app.get_webview_window(window.label()).ok_or(facade::DENIED)?;
                    managed.authorize(&current)?;
                    if !state.vault.lock.is_unlocked(envelope){return Err(facade::LOCKED);}
                    let grant=SelectedSource::from_native_selection(choice.into_path().map_err(|_|facade::INVALID)?);
                    managed.core(&app)?.import_native_selection(envelope,Some(grant))
                },
                "recommend_issues"=>{
                    let core=managed.core(&app)?;
                    let context=core.call(operation,payload)?;
                    let state=app.try_state::<AppState>().ok_or(facade::UNAVAILABLE)?;
                    let response=tauri::async_runtime::block_on(state.agent.call("firewall_migration.recommend",context.clone()))
                        .map_err(|_|facade::ADVICE_UNAVAILABLE)?;
                    let current=app.get_webview_window(window.label()).ok_or(facade::DENIED)?;
                    managed.authorize(&current)?;
                    if core.call(operation,payload)? != context {return Err(facade::RELOAD_REPORT);}
                    let AgentResponse::Done{result}=response else{return Err(facade::ADVICE_UNAVAILABLE);};
                    if !facade::valid_advice_answer(&result){return Err(facade::ADVICE_UNAVAILABLE);}
                    Ok(json!({"findingKey":context["findingKey"],"recommendation":result["recommendation"],"validation":result["validation"],"cautions":result["cautions"]}))
                },
                _=>managed.core(&app)?.call(operation,payload),
            }
        })();
        admitted.finish(result).and_then(|reply|serde_json::to_value(reply).map_err(|_|facade::UNAVAILABLE)).map_err(|_|None)
    }).await.map_err(|_|None)?
}
