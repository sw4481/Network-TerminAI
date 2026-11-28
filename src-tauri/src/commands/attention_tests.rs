use super::*;
use crate::attention::{AttentionReason, AttentionSignal};

fn database() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE tabs (id TEXT PRIMARY KEY, closed_at TEXT); INSERT INTO tabs VALUES ('tab', NULL), ('closed', 'now');").unwrap();
    db
}

fn source() -> AttentionSource {
    AttentionSource::AgentPanel {
        tab_id: "tab".into(),
        agent_id: "general".into(),
    }
}

#[test]
fn preference_roundtrip_and_malformed_default() {
    let db = database();
    assert!(!read_enabled_preference(&db).unwrap());
    write_enabled_preference(&db, true).unwrap();
    assert!(read_enabled_preference(&db).unwrap());
    write_enabled_preference(&db, false).unwrap();
    assert!(!read_enabled_preference(&db).unwrap());
    for malformed in ["", "yes", "on", "TRUE", "null", "{}", "2"] {
        db.execute("UPDATE app_flags SET value = ?1", [malformed])
            .unwrap();
        assert!(!read_enabled_preference(&db).unwrap());
    }
}

#[test]
fn malformed_sqlite_type_defaults_off() {
    let db = database();
    write_enabled_preference(&db, true).unwrap();
    db.execute("UPDATE app_flags SET value = x'74727565'", [])
        .unwrap();
    assert!(!read_enabled_preference(&db).unwrap());
}

#[test]
fn preference_failure_does_not_mutate_model() {
    let db = database();
    let manager = AttentionManager::new();
    db.execute_batch("PRAGMA query_only = ON;").unwrap();
    let before = manager.snapshot();
    assert!(persist_enabled(&db, &manager, true).is_err());
    assert_eq!(manager.snapshot(), before);
    assert!(read_enabled_preference(&db).is_err());
}

#[test]
fn caller_policy_is_exact_and_operation_specific() {
    for operation in [CallerOperation::Read, CallerOperation::Dismiss] {
        assert!(check_caller("main", operation).is_ok());
        assert!(check_caller("attention", operation).is_ok());
        for other in ["attention-1", "terminal-1", "editor-1", "", "Main"] {
            assert!(check_caller(other, operation).is_err());
        }
    }
    assert!(check_caller("main", CallerOperation::MainOnly).is_ok());
    for other in ["attention", "attention-1", "terminal-1", "editor-1", ""] {
        assert!(check_caller(other, CallerOperation::MainOnly).is_err());
    }
}

#[test]
fn frontend_publication_accepts_only_live_agent_panel_sources() {
    let db = database();
    let manager = AttentionManager::new();
    let enabled = manager.set_enabled(true);
    let mut publication = AttentionPublication {
        epoch: enabled.epoch,
        source: source(),
        run_id: "run".into(),
        sequence: 1,
        signal: AttentionSignal::Started,
        incident_id: None,
        reason: None,
    };
    assert!(validate_publication(&db, &publication).is_ok());
    publication.source = AttentionSource::Terminal {
        backend_pty_id: "pty".into(),
        pty_generation: "generation".into(),
    };
    assert!(validate_publication(&db, &publication).is_err());
    for tab_id in ["closed", "missing", "tab\n", ""] {
        publication.source = AttentionSource::AgentPanel {
            tab_id: tab_id.into(),
            agent_id: "general".into(),
        };
        assert!(validate_publication(&db, &publication).is_err());
    }
    publication.source = source();
    for invalid in [
        "".to_string(),
        "x".repeat(257),
        "run\0".into(),
        "run\u{7f}".into(),
    ] {
        publication.run_id = invalid.clone();
        assert!(validate_publication(&db, &publication).is_err());
        publication.run_id = "run".into();
        publication.incident_id = Some(invalid);
        assert!(validate_publication(&db, &publication).is_err());
        publication.incident_id = None;
    }
    publication.source = AttentionSource::AgentPanel {
        tab_id: "tab".into(),
        agent_id: "a\n".into(),
    };
    assert!(validate_publication(&db, &publication).is_err());
}

#[test]
fn serde_rejects_unknown_fields_and_enums() {
    let base = serde_json::json!({"epoch":"epoch", "source":{"kind":"agent_panel", "tab_id":"tab", "agent_id":"general"}, "run_id":"run", "sequence":1, "signal":"started"});
    assert!(serde_json::from_value::<AttentionPublication>(base.clone()).is_ok());
    for (field, value) in [
        ("signal", serde_json::json!("arbitrary")),
        ("reason", serde_json::json!("private text")),
        ("raw_output", serde_json::json!("private text")),
    ] {
        let mut invalid = base.clone();
        invalid[field] = value;
        assert!(serde_json::from_value::<AttentionPublication>(invalid).is_err());
    }
    let mut invalid = base;
    invalid["source"]["window_label"] = serde_json::json!("main");
    assert!(serde_json::from_value::<AttentionPublication>(invalid).is_err());
}

#[test]
fn successful_preference_transition_is_idempotent_and_visit_keeps_input() {
    let db = database();
    let manager = AttentionManager::new();
    let enabled = persist_enabled(&db, &manager, true).unwrap();
    assert_eq!(persist_enabled(&db, &manager, true).unwrap(), enabled);
    let mut p = AttentionPublication {
        epoch: enabled.epoch,
        source: source(),
        run_id: "run".into(),
        sequence: 1,
        signal: AttentionSignal::Started,
        incident_id: None,
        reason: None,
    };
    manager.publish(p.clone()).unwrap();
    p.sequence = 2;
    p.signal = AttentionSignal::NeedsInput;
    p.incident_id = Some("incident".into());
    p.reason = Some(AttentionReason::ApprovalRequired);
    let waiting = manager.publish(p).unwrap();
    assert_eq!(
        manager.visit_notice(&source(), &waiting.notices[0].notice_id),
        waiting
    );
    db.execute_batch("PRAGMA query_only = ON;").unwrap();
    assert!(persist_enabled(&db, &manager, false).is_err());
    assert_eq!(manager.snapshot(), waiting);
}

#[test]
fn detached_owner_matches_only_internal_exact_terminal_url() {
    let terminal = AttentionSource::Terminal {
        backend_pty_id: "pty".into(),
        pty_generation: "generation".into(),
    };
    for url in [
        "tauri://localhost/index.html?view=terminal-detached&tab_id=pty",
        "http://localhost:1420/index.html?tab_id=pty&view=terminal-detached",
        "http://tauri.localhost/index.html?view=terminal-detached&tab_id=pty",
    ] {
        let url = tauri::Url::parse(url).unwrap();
        assert!(detached_source_owner("terminal-owner", &url, &terminal));
        for label in ["main", "attention", "editor-owner", "terminal-"] {
            assert!(!detached_source_owner(label, &url, &terminal));
        }
        assert!(!detached_source_owner("terminal-owner", &url, &source()));
    }
    for url in [
        "https://example.invalid/index.html?view=terminal-detached&tab_id=pty",
        "http://localhost:1421/index.html?view=terminal-detached&tab_id=pty",
        "http://localhost:1420/foreign.html?view=terminal-detached&tab_id=pty",
        "tauri://localhost/index.html?view=terminal-detached&tab_id=other",
        "tauri://localhost/index.html?view=editor&tab_id=pty",
        "tauri://localhost/index.html?view=terminal-detached&tab_id=pty&tab_id=other",
        "tauri://localhost/index.html?view=terminal-detached&view=editor&tab_id=pty",
        "tauri://localhost/index.html?view=terminal-detached&tab_id=pty&untrusted=1",
        "tauri://localhost/index.html?view=terminal-detached&tab_id=pty#foreign",
        "tauri://user@localhost/index.html?view=terminal-detached&tab_id=pty",
    ] {
        assert!(
            !detached_source_owner(
                "terminal-owner",
                &tauri::Url::parse(url).unwrap(),
                &terminal
            ),
            "accepted foreign owner URL"
        );
    }
}

#[test]
fn captions_use_only_open_tab_titles_and_bounded_humanized_ids() {
    let db = database();
    db.execute_batch("ALTER TABLE tabs ADD COLUMN title TEXT;")
        .unwrap();
    db.execute(
        "UPDATE tabs SET title = ?1 WHERE id = 'tab'",
        ["Lab\nRouter\0"],
    )
    .unwrap();
    assert_eq!(source_caption(&db, &source()), "General · LabRouter");
    let terminal = AttentionSource::Terminal {
        backend_pty_id: "tab".into(),
        pty_generation: "generation".into(),
    };
    assert_eq!(source_caption(&db, &terminal), "LabRouter");
    db.execute(
        "UPDATE tabs SET title = ?1 WHERE id = 'tab'",
        ["界".repeat(200)],
    )
    .unwrap();
    let label = source_caption(&db, &source());
    assert_eq!(label.chars().count(), 80);
    assert!(!label.chars().any(char::is_control));
    let agent = AttentionSource::AgentPanel {
        tab_id: "missing".into(),
        agent_id: "network_architect".into(),
    };
    assert_eq!(
        source_caption(&db, &agent),
        "Network Architect · Conversation"
    );
    let closed = AttentionSource::Terminal {
        backend_pty_id: "closed".into(),
        pty_generation: "generation".into(),
    };
    db.execute(
        "UPDATE tabs SET title = 'Do not expose closed title' WHERE id = 'closed'",
        [],
    )
    .unwrap();
    assert_eq!(source_caption(&db, &closed), "Terminal closed");
}

#[test]
fn readonly_view_labels_are_keyed_by_notice_without_changing_model() {
    let db = database();
    db.execute_batch(
        "ALTER TABLE tabs ADD COLUMN title TEXT; UPDATE tabs SET title = 'Lab' WHERE id = 'tab';",
    )
    .unwrap();
    let manager = AttentionManager::new();
    let enabled = manager.set_enabled(true);
    let mut publication = AttentionPublication {
        epoch: enabled.epoch,
        source: source(),
        run_id: "run".into(),
        sequence: 1,
        signal: AttentionSignal::Started,
        incident_id: None,
        reason: None,
    };
    manager.publish(publication.clone()).unwrap();
    publication.sequence = 2;
    publication.signal = AttentionSignal::Finished;
    let snapshot = manager.publish(publication).unwrap();
    let view = view_state(&db, &snapshot);
    assert_eq!(
        view.source_labels
            .get(&snapshot.notices[0].notice_id)
            .unwrap(),
        "General · Lab"
    );
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["revision"], snapshot.revision);
    assert!(json.get("snapshot").is_none());
    assert_eq!(manager.snapshot(), snapshot);
}

fn recording_channel(
    log: std::sync::Arc<Mutex<Vec<serde_json::Value>>>,
) -> Channel<AttentionViewUpdate> {
    Channel::new(move |body| {
        let tauri::ipc::InvokeResponseBody::Json(json) = body else {
            panic!("expected typed JSON");
        };
        log.lock().push(serde_json::from_str(&json).unwrap());
        Ok(())
    })
}

#[test]
fn private_subscription_requires_exact_attention_enabled_and_valid_id() {
    assert!(subscription_policy("main", false, false, None, None).is_ok());
    assert!(subscription_policy("attention", false, false, None, Some("old")).is_ok());
    assert!(subscription_policy("attention", true, true, Some("new"), None).is_ok());
    for label in ["main", "attention-1", "terminal-1", "editor-1", ""] {
        assert!(subscription_policy(label, true, true, Some("new"), None).is_err());
        assert!(subscription_policy(label, true, false, None, Some("old")).is_err());
    }
    assert!(subscription_policy("attention", false, true, Some("new"), None).is_err());
    assert!(subscription_policy("attention", true, true, None, None).is_err());
    assert!(subscription_policy("attention", true, false, Some("new"), None).is_err());
    assert!(subscription_policy("attention", true, true, Some("new"), Some("old")).is_err());
    for invalid in ["".to_owned(), "x".repeat(257), "id\0".into(), "id\n".into()] {
        assert!(subscription_policy("attention", true, true, Some(&invalid), None).is_err());
        assert!(subscription_policy("attention", false, false, None, Some(&invalid)).is_err());
    }
}

#[test]
fn old_unsubscribe_cannot_remove_new_private_subscriber() {
    let manager = AttentionManager::new();
    manager.set_enabled(true);
    let slot = Mutex::new(None);
    let old = std::sync::Arc::new(Mutex::new(Vec::new()));
    let new = std::sync::Arc::new(Mutex::new(Vec::new()));
    register_view(
        &slot,
        &manager,
        "attention",
        AttentionSubscription {
            id: "old".into(),
            channel: recording_channel(old.clone()),
        },
    )
    .unwrap();
    register_view(
        &slot,
        &manager,
        "attention",
        AttentionSubscription {
            id: "new".into(),
            channel: recording_channel(new.clone()),
        },
    )
    .unwrap();
    unsubscribe_view(&slot, "attention", "old").unwrap();
    send_view_update(&slot, AttentionViewUpdate::Keyboard).unwrap();
    assert!(old.lock().is_empty());
    assert_eq!(*new.lock(), vec![serde_json::json!({"type":"keyboard"})]);
    unsubscribe_view(&slot, "attention", "new").unwrap();
    send_view_update(&slot, AttentionViewUpdate::Keyboard).unwrap();
    assert_eq!(new.lock().len(), 1);
}

#[test]
fn typed_channel_sends_only_view_dto_and_keyboard_protocol() {
    let manager = AttentionManager::new();
    manager.set_enabled(true);
    let slot = Mutex::new(None);
    let log = std::sync::Arc::new(Mutex::new(Vec::new()));
    register_view(
        &slot,
        &manager,
        "attention",
        AttentionSubscription {
            id: "view".into(),
            channel: recording_channel(log.clone()),
        },
    )
    .unwrap();
    let snapshot = manager.snapshot();
    let view = view_state(&database(), &snapshot);
    send_view_update(&slot, AttentionViewUpdate::State { state: view }).unwrap();
    let messages = log.lock();
    assert_eq!(messages[0]["type"], "state");
    assert_eq!(messages[0]["state"]["revision"], snapshot.revision);
    assert!(messages[0]["state"]["source_labels"].is_object());
    assert!(messages[0]["state"].get("snapshot").is_none());
}

#[test]
fn failed_private_send_clears_only_that_subscription() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    let manager = AttentionManager::new();
    manager.set_enabled(true);
    let slot = Mutex::new(None);
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let channel = Channel::new(move |_| {
        observed.fetch_add(1, Ordering::Relaxed);
        Err(std::io::Error::other("closed").into())
    });
    register_view(
        &slot,
        &manager,
        "attention",
        AttentionSubscription {
            id: "failed".into(),
            channel,
        },
    )
    .unwrap();
    assert!(send_view_update(&slot, AttentionViewUpdate::Keyboard).is_err());
    send_view_update(&slot, AttentionViewUpdate::Keyboard).unwrap();
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

#[test]
fn failed_old_channel_preserves_replacement_even_when_id_reused() {
    use std::sync::Arc;
    let manager = Arc::new(AttentionManager::new());
    manager.set_enabled(true);
    let slot = Arc::new(Mutex::new(None));
    let log = Arc::new(Mutex::new(Vec::new()));
    let replacement = recording_channel(log.clone());
    let during_send = slot.clone();
    let live_model = manager.clone();
    let channel = Channel::new(move |_| {
        // This real callback must run outside the slot lock, and can replace its own subscriber.
        register_view(
            &during_send,
            &live_model,
            "attention",
            AttentionSubscription {
                id: "same".into(),
                channel: replacement.clone(),
            },
        )
        .unwrap();
        Err(std::io::Error::other("closed").into())
    });
    register_view(
        &slot,
        &manager,
        "attention",
        AttentionSubscription {
            id: "same".into(),
            channel,
        },
    )
    .unwrap();
    assert!(send_view_update(&slot, AttentionViewUpdate::Keyboard).is_err());
    send_view_update(&slot, AttentionViewUpdate::Keyboard).unwrap();
    assert_eq!(log.lock().len(), 1);
}

#[test]
fn disable_cleanup_stops_delivery_and_rejects_new_subscription() {
    let manager = AttentionManager::new();
    manager.set_enabled(true);
    let slot = Mutex::new(None);
    let log = std::sync::Arc::new(Mutex::new(Vec::new()));
    register_view(
        &slot,
        &manager,
        "attention",
        AttentionSubscription {
            id: "view".into(),
            channel: recording_channel(log.clone()),
        },
    )
    .unwrap();
    manager.set_enabled(false);
    clear_view(&slot);
    assert!(register_view(
        &slot,
        &manager,
        "attention",
        AttentionSubscription {
            id: "late".into(),
            channel: recording_channel(log.clone())
        }
    )
    .is_err());
    send_view_update(&slot, AttentionViewUpdate::Keyboard).unwrap();
    assert!(log.lock().is_empty());
    unsubscribe_view(&slot, "attention", "view").unwrap();
}
