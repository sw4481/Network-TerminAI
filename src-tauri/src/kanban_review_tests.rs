use super::*;

fn fixture() -> (crate::database::Database, RunStart) {
    let database = crate::database::Database::new_in_memory().unwrap();
    let conn = database.conn();
    conn.execute(
        "INSERT INTO kanban_tasks(id,title,status) VALUES ('task','Synthetic','running')",
        [],
    )
    .unwrap();
    conn.execute("INSERT INTO kanban_runs(id,task_id,generation,attempt,status) VALUES ('run','task',0,1,'running')", []).unwrap();
    let run = RunStart {
        task: KanbanRepo::task(conn, "task").unwrap().unwrap(),
        run_id: "run".into(),
        attempt: 1,
    };
    (database, run)
}

fn review(conn: &Connection, status: &str) {
    conn.execute(
        "UPDATE kanban_tasks SET result='Complete provisional report' WHERE id='task'",
        [],
    )
    .unwrap();
    KanbanRepo::activity(
        conn,
        "task",
        Some("run"),
        "review_started",
        "Reviewing result",
        json!({}),
    )
    .unwrap();
    KanbanRepo::activity(conn, "task", Some("run"), "review_result", "Review verdict", json!({"status": status,"criteria":[{"name":"Synthetic criterion","passed":status=="satisfied","gap":""}]})).unwrap();
}

#[test]
fn review_timeout_preserves_report_in_review_not_failed_execution() {
    let (database, run) = fixture();
    let conn = database.conn();
    review(conn, "unavailable");
    let status = persist_run_outcome(
        conn,
        &run,
        Err("Kanban run exceeded its wall-clock deadline".into()),
    )
    .unwrap();
    assert_eq!(status, "review");
    let detail = KanbanRepo::detail(conn, "task").unwrap().unwrap();
    assert_eq!(
        detail.task.result.as_deref(),
        Some("Complete provisional report")
    );
    assert_eq!(detail.runs[0].status, "review");
    assert!(detail.runs[0].error.as_ref().unwrap().contains("deadline"));
}

#[test]
fn unpassed_or_missing_review_cannot_auto_complete() {
    for verdict in ["needs_revision", "failed", "grader_error", "unknown"] {
        let (database, run) = fixture();
        let conn = database.conn();
        review(conn, verdict);
        assert_eq!(
            persist_run_outcome(
                conn,
                &run,
                Ok(("agent".into(), "Complete provisional report".into()))
            )
            .unwrap(),
            "review"
        );
    }
    let (database, run) = fixture();
    assert_eq!(
        persist_run_outcome(
            database.conn(),
            &run,
            Ok(("agent".into(), "Draft without review".into()))
        )
        .unwrap(),
        "review"
    );
}

#[test]
fn satisfied_review_can_finish_but_human_review_mode_stays_review() {
    for mode in ["autonomous", "human_review"] {
        let (database, mut run) = fixture();
        let conn = database.conn();
        run.task.completion_mode = mode.into();
        review(conn, "satisfied");
        KanbanRepo::activity(
            conn,
            "task",
            Some("run"),
            "review_complete",
            "Reviewed report completed",
            json!({}),
        )
        .unwrap();
        let status = persist_run_outcome(
            conn,
            &run,
            Ok(("agent".into(), "Complete provisional report".into())),
        )
        .unwrap();
        assert_eq!(
            status,
            if mode == "autonomous" {
                "done"
            } else {
                "review"
            }
        );
    }
}

#[test]
fn execution_failure_before_review_is_blocked_and_report_is_not_erased() {
    let (database, run) = fixture();
    let conn = database.conn();
    conn.execute(
        "UPDATE kanban_tasks SET result='Provisional' WHERE id='task'",
        [],
    )
    .unwrap();
    assert_eq!(
        persist_run_outcome(conn, &run, Err("transport lost before review".into())).unwrap(),
        "blocked"
    );
    assert_eq!(
        KanbanRepo::task(conn, "task")
            .unwrap()
            .unwrap()
            .result
            .as_deref(),
        Some("Provisional")
    );
}

#[test]
fn timeout_defaults_to_thirty_and_validated_settings_persist() {
    let database = crate::database::Database::new_in_memory().unwrap();
    let conn = database.conn();
    assert_eq!(read_timeout(conn).unwrap(), 30);
    write_timeout(conn, 60).unwrap();
    assert_eq!(read_timeout(conn).unwrap(), 60);
    for invalid in [0, 241, u32::MAX] {
        assert!(write_timeout(conn, invalid).is_err());
    }
    assert_eq!(read_timeout(conn).unwrap(), 60);
    conn.execute(
        "UPDATE app_flags SET value='invalid' WHERE key=?1",
        [KANBAN_TIMEOUT_KEY],
    )
    .unwrap();
    assert!(read_timeout(conn).is_err());
    write_timeout(conn, 30).unwrap();
    assert_eq!(read_timeout(conn).unwrap(), 30);
}

#[test]
fn settings_support_existing_two_column_app_flags() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE app_flags(key TEXT PRIMARY KEY,value TEXT NOT NULL)")
        .unwrap();
    assert_eq!(read_timeout(&conn).unwrap(), 30);
    write_timeout(&conn, 75).unwrap();
    assert_eq!(read_timeout(&conn).unwrap(), 75);
}

#[test]
fn passing_verdict_without_clean_final_cannot_mark_done() {
    for stream_error in [false, true] {
        let (database, run) = fixture();
        let conn = database.conn();
        review(conn, "satisfied");
        if stream_error {
            KanbanRepo::activity(
                conn,
                "task",
                Some("run"),
                "review_complete",
                "Reviewed report completed",
                json!({}),
            )
            .unwrap();
            KanbanRepo::activity(
                conn,
                "task",
                Some("run"),
                "error",
                "Graph failed after grading",
                json!({}),
            )
            .unwrap();
        }
        assert_eq!(
            persist_run_outcome(
                conn,
                &run,
                Ok(("agent".into(), "Complete provisional report".into()))
            )
            .unwrap(),
            "review"
        );
    }
}
