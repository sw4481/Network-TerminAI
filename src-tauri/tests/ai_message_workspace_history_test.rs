use ccie_terminal_lib::{db, session};

#[test]
fn ui_only_workspace_answer_survives_reopen_without_creating_a_terminal() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("history.db");
    let conn = db::open_and_migrate(&path).unwrap();
    // Vault, Heartbeat and similar UI-only tabs have no native tabs row.
    let vault_tab_id = uuid::Uuid::new_v4().to_string();
    let agent = Some("custom-integration-fixture");
    let message_id = session::save_ai_message_with_agent(
        &conn,
        &vault_tab_id,
        "assistant",
        "Synthetic completed integration answer",
        1234,
        agent,
    )
    .expect("side-panel answers must save even when the selected workspace has no PTY/tab row");
    assert!(session::list_open_tabs(&conn).unwrap().is_empty());
    let other_id = session::save_ai_message_with_agent(
        &conn,
        &vault_tab_id,
        "assistant",
        "Answer belonging to another agent",
        1235,
        Some("other-agent"),
    )
    .unwrap();
    session::save_session_snapshot(&conn, "history-only", None, None).unwrap();
    drop(conn);

    let reopened = db::open_and_migrate(&path).unwrap();
    let messages = session::get_ai_messages_by_tab_agent(&reopened, &vault_tab_id, agent).unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].id, message_id);
    assert_eq!(
        messages[0].content,
        "Synthetic completed integration answer"
    );
    assert_eq!(messages[0].role, "assistant");
    assert_eq!(messages[0].agent_id.as_deref(), agent);
    let other =
        session::get_ai_messages_by_tab_agent(&reopened, &vault_tab_id, Some("other-agent"))
            .unwrap();
    assert_eq!(other.len(), 1);
    assert_eq!(other[0].id, other_id);
    assert_eq!(other[0].content, "Answer belonging to another agent");
    assert_eq!(other[0].agent_id.as_deref(), Some("other-agent"));
    assert!(session::list_open_tabs(&reopened).unwrap().is_empty());
    let snapshot = session::load_session_snapshot(&reopened, "history-only")
        .unwrap()
        .unwrap();
    assert!(snapshot.tabs.is_empty());
    assert!(
        session::get_ai_messages_by_tab_agent(&reopened, &vault_tab_id, None)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn existing_tab_metadata_and_closed_state_are_preserved_for_uuid_and_legacy_ids() {
    for id in [uuid::Uuid::new_v4().to_string(), "legacy-native-tab".into()] {
        let conn = db::open_and_migrate(std::path::Path::new(":memory:")).unwrap();
        session::create_tab_with_id(&conn, &id, "Existing terminal", "/bin/zsh", "/synthetic")
            .unwrap();
        session::save_ai_message_with_agent(
            &conn,
            &id,
            "user",
            "Synthetic request",
            1,
            Some("fixture"),
        )
        .unwrap();
        let tabs = session::list_open_tabs(&conn).unwrap();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].title, "Existing terminal");
        assert_eq!(tabs[0].shell_cmd, "/bin/zsh");
        assert_eq!(tabs[0].cwd, "/synthetic");
        assert_eq!(tabs[0].tab_type, "terminal");
        session::close_tab(&conn, &id).unwrap();
        session::save_ai_message_with_agent(
            &conn,
            &id,
            "assistant",
            "Late answer",
            2,
            Some("fixture"),
        )
        .unwrap();
        assert!(session::list_open_tabs(&conn).unwrap().is_empty());
        assert_eq!(
            session::get_ai_messages_by_tab_agent(&conn, &id, Some("fixture"))
                .unwrap()
                .len(),
            2
        );
    }
}

#[test]
fn failed_message_insert_rolls_back_a_new_workspace_history_parent() {
    let conn = db::open_and_migrate(std::path::Path::new(":memory:")).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    assert!(session::save_ai_message_with_agent(
        &conn,
        &id,
        "tool_result",
        "Invalid role",
        1,
        None
    )
    .is_err());
    assert!(session::list_conversations(&conn).unwrap().is_empty());
    // This public create preserves an existing row's metadata on conflict: its
    // result proves a failed save left no hidden parent behind.
    let tab = session::create_tab_with_id(&conn, &id, "Actual terminal", "/bin/zsh", "/expected")
        .unwrap();
    assert_eq!(tab.title, "Actual terminal");
    assert_eq!(tab.shell_cmd, "/bin/zsh");
    assert_eq!(tab.cwd, "/expected");
    assert_eq!(session::list_open_tabs(&conn).unwrap().len(), 1);
}
