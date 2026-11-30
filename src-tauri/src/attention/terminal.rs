//! Serialized ingress for low-rate terminal transitions; no parallel notice store.
use super::*;
use crate::commands::AppState;

// ponytail: one global low-rate ingress lock; shard by source only if contention is measured.
static INGRESS: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentHookEvent {
    UserPromptSubmit,
    PermissionRequest,
    PermissionPrompt,
    IdlePrompt,
    PreToolUse,
    PostToolUse,
    PostToolUseFailure,
    Stop,
    CodexTurnComplete,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HookPayload {
    pub epoch: String,
    pub pty_generation: String,
    pub session_id: String,
    pub event: AgentHookEvent,
    #[serde(default)]
    pub response_preview: Option<String>,
}

pub struct AgentHook {
    pub backend_pty_id: String,
    pub payload: HookPayload,
}

fn hook_transition(event: AgentHookEvent) -> Option<(AttentionSignal, Option<AttentionReason>)> {
    use AgentHookEvent::*;
    Some(match event {
        UserPromptSubmit => (AttentionSignal::Started, None),
        PermissionRequest | PermissionPrompt => (
            AttentionSignal::NeedsInput,
            Some(AttentionReason::ApprovalRequired),
        ),
        PreToolUse | PostToolUse | PostToolUseFailure => (AttentionSignal::Resumed, None),
        Stop | CodexTurnComplete => (
            AttentionSignal::Finished,
            Some(AttentionReason::ResponseFinished),
        ),
        IdlePrompt => return None,
    })
}

fn live(state: &AppState, source: &AttentionSource) -> bool {
    live_in(&state.ptys.lock(), source)
}

fn live_in(
    ptys: &std::collections::HashMap<String, crate::pty::PtyHandle>,
    source: &AttentionSource,
) -> bool {
    let AttentionSource::Terminal {
        backend_pty_id,
        pty_generation,
    } = source
    else {
        return false;
    };
    ptys.get(backend_pty_id)
        .is_some_and(|p| p.is_alive() && p.generation() == pty_generation)
}

/// Lock order: ingress → PTYs → core. Callers must release their PTY guard first.
pub fn handle_agent_hook(
    state: &AppState,
    hook: &AgentHook,
) -> Result<Option<AttentionSnapshot>, AttentionError> {
    let _guard = INGRESS.lock();
    let source = AttentionSource::Terminal {
        backend_pty_id: hook.backend_pty_id.clone(),
        pty_generation: hook.payload.pty_generation.clone(),
    };
    if !valid_id(&hook.backend_pty_id)
        || !valid_id(&hook.payload.pty_generation)
        || !valid_id(&hook.payload.session_id)
        || !valid_id(&hook.payload.epoch)
    {
        return Err(AttentionError::InvalidPublication);
    }
    if !live(state, &source) {
        return Ok(None);
    }
    apply_hook(&state.attention, &source, &hook.payload)
}

// Hooks have no shared upstream turn identity/order guarantee. The local ingress
// serializes receipt, but cannot distinguish a delayed same-session old Stop.
fn apply_hook(
    manager: &AttentionManager,
    source: &AttentionSource,
    hook: &HookPayload,
) -> Result<Option<AttentionSnapshot>, AttentionError> {
    let snapshot = manager.snapshot();
    if !snapshot.enabled {
        return Err(AttentionError::Disabled);
    }
    if hook.epoch != snapshot.epoch {
        return Err(AttentionError::StaleEpoch);
    }
    let Some((signal, reason)) = hook_transition(hook.event) else {
        return Ok(None);
    };
    let context = manager.source_context(source);
    let sequence = context.as_ref().map_or(0, |c| c.sequence);
    let publish = |run_id: String, sequence, signal, incident_id, reason| {
        manager.publish_with_preview(
            AttentionPublication {
                epoch: hook.epoch.clone(),
                source: source.clone(),
                run_id,
                sequence,
                signal,
                incident_id,
                reason,
            },
            if signal == AttentionSignal::Finished {
                hook.response_preview
                    .as_deref()
                    .filter(|text| text.len() <= 16000)
            } else {
                None
            },
        )
    };
    if hook.event == AgentHookEvent::UserPromptSubmit {
        return publish(
            new_run(&hook.session_id),
            sequence + 1,
            signal,
            None,
            reason,
        )
        .map(Some);
    }
    if hook.event == AgentHookEvent::CodexTurnComplete {
        // Completion-only adapter: do not claim approval/input/start hook coverage.
        // Never let a completion erase an interrupted permission pause.
        if context
            .as_ref()
            .is_some_and(|c| c.pending_incident_id.is_some())
        {
            return Ok(None);
        }
        let run = new_run(&hook.session_id);
        publish(
            run.clone(),
            sequence + 1,
            AttentionSignal::Started,
            None,
            None,
        )?;
        return publish(run, sequence + 2, signal, None, reason).map(Some);
    }
    let Some(context) = context else {
        return Ok(None);
    };
    if context.settled || !matches_session(&context.run_id, &hook.session_id) {
        return Ok(None);
    }
    if hook.event == AgentHookEvent::Stop {
        if let Some(incident) = context.pending_incident_id {
            // A denied tool may have no PostToolUse/Failure. Current-session Stop
            // proves this response ended, not that background jobs completed.
            publish(
                context.run_id.clone(),
                sequence + 1,
                AttentionSignal::Resumed,
                Some(incident),
                None,
            )?;
            return publish(context.run_id, sequence + 2, signal, None, reason).map(Some);
        }
    }
    let incident = match signal {
        AttentionSignal::NeedsInput => Some(
            context
                .pending_incident_id
                .unwrap_or_else(|| Uuid::new_v4().to_string()),
        ),
        AttentionSignal::Resumed => match context.pending_incident_id {
            Some(id) => Some(id),
            None => return Ok(None),
        },
        _ => None,
    };
    publish(context.run_id, sequence + 1, signal, incident, reason).map(Some)
}

pub fn device_request(
    state: &AppState,
    source: &AttentionSource,
    epoch: &str,
    incident_id: &str,
    reason: AttentionReason,
) -> Result<Option<AttentionSnapshot>, AttentionError> {
    let _guard = INGRESS.lock();
    if !valid_id(incident_id)
        || !incident_id.starts_with("device:")
        || !matches!(
            reason,
            AttentionReason::DevicePassword
                | AttentionReason::DeviceConfirmation
                | AttentionReason::DevicePager
        )
    {
        return Err(AttentionError::InvalidPublication);
    }
    if !live(state, source) {
        return Ok(None);
    }
    apply_device_request(&state.attention, source, epoch, incident_id, reason)
}

fn check_epoch(manager: &AttentionManager, epoch: &str) -> Result<(), AttentionError> {
    let snapshot = manager.snapshot();
    if !snapshot.enabled {
        return Err(AttentionError::Disabled);
    }
    if snapshot.epoch != epoch {
        return Err(AttentionError::StaleEpoch);
    }
    Ok(())
}

fn apply_device_request(
    manager: &AttentionManager,
    source: &AttentionSource,
    epoch: &str,
    incident_id: &str,
    reason: AttentionReason,
) -> Result<Option<AttentionSnapshot>, AttentionError> {
    check_epoch(manager, epoch)?;
    let context = manager.source_context(source);
    if context
        .as_ref()
        .is_some_and(|c| !c.settled && !c.run_id.starts_with("device:"))
    {
        return Ok(None);
    }
    let mut sequence = context.as_ref().map_or(0, |c| c.sequence);
    let run = if context.as_ref().is_none_or(|c| c.settled) {
        sequence += 1;
        let run = format!("device:{}", Uuid::new_v4());
        manager.publish(AttentionPublication {
            epoch: epoch.to_owned(),
            source: source.clone(),
            run_id: run.clone(),
            sequence,
            signal: AttentionSignal::Started,
            incident_id: None,
            reason: None,
        })?;
        run
    } else {
        context.as_ref().unwrap().run_id.clone()
    };
    // A different producer cannot replace an outstanding incident.
    if context
        .as_ref()
        .and_then(|c| c.pending_incident_id.as_deref())
        .is_some_and(|id| id != incident_id)
    {
        return Ok(None);
    }
    manager
        .publish(AttentionPublication {
            epoch: epoch.to_owned(),
            source: source.clone(),
            run_id: run,
            sequence: sequence + 1,
            signal: AttentionSignal::NeedsInput,
            incident_id: Some(incident_id.to_owned()),
            reason: Some(reason),
        })
        .map(Some)
}

pub fn device_resume(
    state: &AppState,
    source: &AttentionSource,
    epoch: &str,
    incident_id: &str,
) -> Result<Option<AttentionSnapshot>, AttentionError> {
    let _guard = INGRESS.lock();
    if !valid_id(incident_id) || !incident_id.starts_with("device:") {
        return Err(AttentionError::InvalidPublication);
    }
    if !live(state, source) {
        return Ok(None);
    }
    apply_device_resume(&state.attention, source, epoch, incident_id)
}

fn apply_device_resume(
    manager: &AttentionManager,
    source: &AttentionSource,
    epoch: &str,
    incident_id: &str,
) -> Result<Option<AttentionSnapshot>, AttentionError> {
    check_epoch(manager, epoch)?;
    let Some(context) = manager.source_context(source) else {
        return Ok(None);
    };
    if !context.run_id.starts_with("device:")
        || context.pending_incident_id.as_deref() != Some(incident_id)
    {
        return Ok(None);
    }
    manager
        .publish(AttentionPublication {
            epoch: epoch.to_owned(),
            source: source.clone(),
            run_id: context.run_id,
            sequence: context.sequence + 1,
            signal: AttentionSignal::Resumed,
            incident_id: Some(incident_id.to_owned()),
            reason: None,
        })
        .map(Some)
}

pub fn remove_terminal(state: &AppState, source: &AttentionSource) -> AttentionSnapshot {
    let _guard = INGRESS.lock();
    state.attention.remove_source(source)
}
fn valid_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && !value.chars().any(char::is_control)
}
fn new_run(session: &str) -> String {
    format!("agent:{}:{}", session, Uuid::new_v4())
}
fn matches_session(run: &str, session: &str) -> bool {
    run.strip_prefix("agent:")
        .and_then(|run| run.rsplit_once(':'))
        .is_some_and(|(s, _)| s == session)
}

#[cfg(test)]
#[path = "terminal_tests.rs"]
mod tests;
