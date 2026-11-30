use super::*;

fn source() -> AttentionSource {
    AttentionSource::Terminal {
        backend_pty_id: "pty".into(),
        pty_generation: "generation".into(),
    }
}
fn hook(manager: &AttentionManager, session: &str, event: AgentHookEvent) -> HookPayload {
    HookPayload {
        epoch: manager.snapshot().epoch,
        pty_generation: "generation".into(),
        session_id: session.into(),
        event,
        response_preview: None,
    }
}

#[test]
fn device_epoch_matching_incident_and_coding_isolation() {
    let manager = AttentionManager::new();
    let epoch = manager.set_enabled(true).epoch;
    let source = source();
    apply_device_request(
        &manager,
        &source,
        &epoch,
        "device:first",
        AttentionReason::DevicePassword,
    )
    .unwrap();
    assert!(manager
        .source_context(&source)
        .unwrap()
        .run_id
        .starts_with("device:"));
    assert!(apply_device_resume(&manager, &source, &epoch, "device:old")
        .unwrap()
        .is_none());
    assert_eq!(
        manager.snapshot().notices[0].confidence,
        AttentionConfidence::Heuristic
    );
    apply_device_resume(&manager, &source, &epoch, "device:first").unwrap();
    assert!(manager.snapshot().notices.is_empty());
    apply_hook(
        &manager,
        &source,
        &hook(&manager, "coding", AgentHookEvent::UserPromptSubmit),
    )
    .unwrap();
    apply_hook(
        &manager,
        &source,
        &hook(&manager, "coding", AgentHookEvent::PermissionRequest),
    )
    .unwrap();
    let pending = manager.source_context(&source).unwrap();
    assert!(apply_device_request(
        &manager,
        &source,
        &epoch,
        "device:second",
        AttentionReason::DevicePager
    )
    .unwrap()
    .is_none());
    assert!(apply_device_resume(
        &manager,
        &source,
        &epoch,
        pending.pending_incident_id.as_deref().unwrap()
    )
    .unwrap()
    .is_none());
    assert_eq!(manager.source_context(&source), Some(pending));
    manager.set_enabled(false);
    manager.set_enabled(true);
    assert_eq!(
        apply_device_request(
            &manager,
            &source,
            &epoch,
            "device:first",
            AttentionReason::DevicePassword
        ),
        Err(AttentionError::StaleEpoch)
    );
    assert_eq!(
        apply_device_resume(&manager, &source, &epoch, "device:first"),
        Err(AttentionError::StaleEpoch)
    );
    assert!(manager.source_context(&source).is_none());
}

#[test]
fn denied_tool_stop_clears_current_permission_then_finishes() {
    let manager = AttentionManager::new();
    manager.set_enabled(true);
    let source = source();
    apply_hook(
        &manager,
        &source,
        &hook(&manager, "s", AgentHookEvent::UserPromptSubmit),
    )
    .unwrap();
    apply_hook(
        &manager,
        &source,
        &hook(&manager, "s", AgentHookEvent::PermissionRequest),
    )
    .unwrap();
    let before = manager.source_context(&source).unwrap();
    let done = apply_hook(
        &manager,
        &source,
        &hook(&manager, "s", AgentHookEvent::Stop),
    )
    .unwrap()
    .unwrap();
    let after = manager.source_context(&source).unwrap();
    assert_eq!(after.sequence, before.sequence + 2);
    assert!(after.pending_incident_id.is_none());
    assert!(after.settled);
    assert_eq!(done.notices[0].reason, AttentionReason::ResponseFinished);
}

#[test]
fn approved_tool_post_events_clear_permission_without_settling_run() {
    for event in ["post_tool_use", "post_tool_use_failure"] {
        let manager = AttentionManager::new();
        manager.set_enabled(true);
        let source = source();
        apply_hook(
            &manager,
            &source,
            &hook(&manager, "s", AgentHookEvent::UserPromptSubmit),
        )
        .unwrap();
        apply_hook(
            &manager,
            &source,
            &hook(&manager, "s", AgentHookEvent::PermissionRequest),
        )
        .unwrap();
        let event: AgentHookEvent = serde_json::from_value(serde_json::json!(event)).unwrap();
        apply_hook(&manager, &source, &hook(&manager, "s", event)).unwrap();
        let context = manager.source_context(&source).unwrap();
        assert!(context.pending_incident_id.is_none());
        assert!(!context.settled);
        assert!(manager.snapshot().notices.is_empty());
        let done = apply_hook(
            &manager,
            &source,
            &hook(&manager, "s", AgentHookEvent::Stop),
        )
        .unwrap()
        .unwrap();
        assert_eq!(done.notices[0].kind, AttentionKind::Finished);
    }
}

#[test]
fn permission_pause_ignores_stale_session_until_matching_resume() {
    let manager = AttentionManager::new();
    manager.set_enabled(true);
    let source = source();
    assert!(apply_hook(
        &manager,
        &source,
        &hook(&manager, "s", AgentHookEvent::Stop)
    )
    .unwrap()
    .is_none());
    apply_hook(
        &manager,
        &source,
        &hook(&manager, "s", AgentHookEvent::UserPromptSubmit),
    )
    .unwrap();
    apply_hook(
        &manager,
        &source,
        &hook(&manager, "s", AgentHookEvent::PermissionRequest),
    )
    .unwrap();
    let incident = manager.source_context(&source).unwrap().pending_incident_id;
    apply_hook(
        &manager,
        &source,
        &hook(&manager, "s", AgentHookEvent::PermissionPrompt),
    )
    .unwrap();
    assert_eq!(
        manager.source_context(&source).unwrap().pending_incident_id,
        incident
    );
    assert!(apply_hook(
        &manager,
        &source,
        &hook(&manager, "old-session", AgentHookEvent::Stop)
    )
    .unwrap()
    .is_none());
    assert!(apply_hook(
        &manager,
        &source,
        &hook(&manager, "old-session", AgentHookEvent::PreToolUse)
    )
    .unwrap()
    .is_none());
    assert_eq!(
        manager.snapshot().notices[0].kind,
        AttentionKind::NeedsInput
    );
    apply_hook(
        &manager,
        &source,
        &hook(&manager, "s", AgentHookEvent::PreToolUse),
    )
    .unwrap();
    let snapshot = apply_hook(
        &manager,
        &source,
        &hook(&manager, "s", AgentHookEvent::Stop),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        snapshot.notices[0].reason,
        AttentionReason::ResponseFinished
    );
}

#[test]
fn epoch_and_sequence_survive_turn_changes_without_retagging() {
    let manager = AttentionManager::new();
    manager.set_enabled(true);
    let source = source();
    let old = hook(&manager, "s", AgentHookEvent::UserPromptSubmit);
    apply_hook(&manager, &source, &old).unwrap();
    let first = manager.source_context(&source).unwrap();
    apply_hook(&manager, &source, &old).unwrap();
    let next = manager.source_context(&source).unwrap();
    assert_ne!(first.run_id, next.run_id);
    assert_eq!(next.sequence, first.sequence + 1);
    manager.set_enabled(false);
    manager.set_enabled(true);
    assert_eq!(
        apply_hook(&manager, &source, &old),
        Err(AttentionError::StaleEpoch)
    );
    assert!(manager.snapshot().notices.is_empty());
}

#[test]
fn codex_completion_only_synthesizes_started_without_erasing_pause() {
    let manager = AttentionManager::new();
    manager.set_enabled(true);
    let source = source();
    let done = hook(&manager, "codex-thread", AgentHookEvent::CodexTurnComplete);
    let snapshot = apply_hook(&manager, &source, &done).unwrap().unwrap();
    assert_eq!(snapshot.notices[0].kind, AttentionKind::Finished);
    assert_eq!(manager.source_context(&source).unwrap().sequence, 2);
    apply_hook(
        &manager,
        &source,
        &hook(&manager, "claude-session", AgentHookEvent::UserPromptSubmit),
    )
    .unwrap();
    apply_hook(
        &manager,
        &source,
        &hook(
            &manager,
            "claude-session",
            AgentHookEvent::PermissionRequest,
        ),
    )
    .unwrap();
    assert!(apply_hook(&manager, &source, &done).unwrap().is_none());
    assert_eq!(
        manager.snapshot().notices[0].kind,
        AttentionKind::NeedsInput
    );
}

#[tokio::test]
async fn unknown_and_replaced_generation_fail_closed() {
    let mut ptys = std::collections::HashMap::new();
    assert!(!live_in(&ptys, &source()));
    let (tx, _rx) = tokio::sync::mpsc::channel(16);
    let handle = crate::pty::spawn_pty(
        crate::pty::PtyOptions {
            shell: if cfg!(windows) {
                "cmd.exe".into()
            } else {
                "/bin/sh".into()
            },
            args: vec![],
            cwd: std::env::temp_dir().to_string_lossy().into_owned(),
            cols: 80,
            rows: 24,
            pane_id: Some("pty".into()),
            claude_config_dir: None,
        },
        tx,
    )
    .await
    .unwrap();
    let current = AttentionSource::Terminal {
        backend_pty_id: "pty".into(),
        pty_generation: handle.generation().to_owned(),
    };
    ptys.insert("pty".into(), handle);
    assert!(live_in(&ptys, &current));
    assert!(!live_in(&ptys, &source()));
    ptys.remove("pty").unwrap().kill().unwrap();
    assert!(!live_in(&ptys, &current));
}

#[cfg(unix)]
#[tokio::test]
async fn generation_is_exported_before_child_spawn() {
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    let handle = crate::pty::spawn_pty(
        crate::pty::PtyOptions {
            shell: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "printf 'generation=%s\\n' \"$CCIE_PTY_GENERATION\"; read unused".into(),
            ],
            cwd: std::env::temp_dir().to_string_lossy().into_owned(),
            cols: 80,
            rows: 24,
            pane_id: None,
            claude_config_dir: None,
        },
        tx,
    )
    .await
    .unwrap();
    let expected = format!("generation={}", handle.generation());
    let observed = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        let mut output = Vec::new();
        while let Some(event) = rx.recv().await {
            if let crate::pty::PtyEvent::Output { bytes } = event {
                output.extend(bytes);
                if String::from_utf8_lossy(&output).contains(&expected) {
                    return true;
                }
            }
        }
        false
    })
    .await;
    let _ = handle.kill();
    assert!(observed.unwrap_or(false));
}

#[test]
fn permission_is_not_idle_and_stop_is_response_only() {
    assert_eq!(
        hook_transition(AgentHookEvent::PermissionRequest),
        Some((
            AttentionSignal::NeedsInput,
            Some(AttentionReason::ApprovalRequired)
        ))
    );
    assert_eq!(hook_transition(AgentHookEvent::IdlePrompt), None);
    assert_eq!(
        hook_transition(AgentHookEvent::Stop),
        Some((
            AttentionSignal::Finished,
            Some(AttentionReason::ResponseFinished)
        ))
    );
}

#[test]
fn wire_hook_rejects_unbounded_and_unknown_metadata() {
    let value = serde_json::json!({"epoch":"e","pty_generation":"g","session_id":"s","event":"stop","message":"private"});
    assert!(serde_json::from_value::<HookPayload>(value).is_err());
    assert!(!valid_id(&"x".repeat(129)));
    assert!(!valid_id("line\nbreak"));
}

#[test]
fn session_correlation_is_unambiguous() {
    let run = new_run("session-one");
    assert!(matches_session(&run, "session-one"));
    assert!(!matches_session(&run, "session"));
    assert!(!matches_session("device:some-run", "device"));
    assert_ne!(run, new_run("session-one"));
}
