use super::*;

fn database() -> Arc<Mutex<Connection>> {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    conn.execute_batch(include_str!("../migrations/V0092__kanban.sql"))
        .unwrap();
    Arc::new(Mutex::new(conn))
}
fn seed(conn: &Connection, status: &str) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    conn.execute("INSERT INTO kanban_tasks(id,title,details,pane_context,status,result) VALUES (?1,'Inspect routing','Check routes','pasted route output',?2,'Previous report')", params![id,status]).unwrap();
    if status != "ready" {
        let run_status = match status {
            "blocked" => "failed",
            other => other,
        };
        conn.execute(
            "INSERT INTO kanban_runs(id,task_id,generation,attempt,status) VALUES (?1,?2,0,1,?3)",
            params![format!("run-{id}"), id, run_status],
        )
        .unwrap();
    }
    id
}
fn action(conn: &Connection, id: &str, target: &str) -> KanbanAction {
    KanbanAction {
        id: id.into(),
        target: target.into(),
        expected_status: KanbanRepo::task(conn, id).unwrap().unwrap().status,
        expected_run_id: latest_run(conn, id).unwrap(),
        feedback: None,
        resume_without_feedback: false,
        confirm_stop: false,
    }
}

#[tokio::test]
async fn feedback_requeues_once_and_reaches_execution_prompt() {
    let db = database();
    let id = seed(&db.lock(), "review");
    let mut input = action(&db.lock(), &id, "running");
    input.feedback = Some("Please verify the next hop".into());
    perform(db.clone(), input.clone(), || {}).await.unwrap();
    assert!(perform(db.clone(), input, || {}).await.is_err());
    let conn = db.lock();
    let detail = KanbanRepo::detail(&conn, &id).unwrap().unwrap();
    assert_eq!(detail.task.status, "ready");
    assert_eq!(detail.task.result.as_deref(), Some("Previous report"));
    assert_eq!(detail.runs.len(), 1);
    assert_eq!(detail.history.len(), 2);
    let run = claim_next_task(&conn).unwrap();
    assert_eq!(run.task.id, id);
    assert!(
        KanbanRepo::task(&conn, &id)
            .unwrap()
            .unwrap()
            .result
            .is_none(),
        "old evidence cannot become a fresh candidate"
    );
    let prompt = continuation_prompt(&conn, &run.task).unwrap();
    for expected in [
        "Inspect routing",
        "Check routes",
        "pasted route output",
        "Previous report",
        "Please verify the next hop",
    ] {
        assert!(prompt.contains(expected), "missing {expected}");
    }
}

#[test]
fn feedback_choice_is_explicit_and_stale_submissions_fail() {
    let db = database();
    let conn = db.lock();
    let id = seed(&conn, "review");
    let mut input = action(&conn, &id, "ready");
    assert!(begin(&conn, &input).is_err());
    input.feedback = Some("  ".into());
    assert!(begin(&conn, &input).is_err());
    input.feedback = Some("revision".into());
    input.resume_without_feedback = true;
    assert!(begin(&conn, &input).is_err());
    input.feedback = None;
    begin(&conn, &input).unwrap();
    assert_eq!(
        KanbanRepo::task(&conn, &id).unwrap().unwrap().status,
        "ready"
    );
    assert_eq!(history(&conn, &id).unwrap().len(), 1);
    assert!(begin(&conn, &input).is_err());
}

#[test]
fn feedback_survives_reopen_and_recent_activity_limit() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("tasks.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(include_str!("../migrations/V0092__kanban.sql"))
        .unwrap();
    let id = seed(&conn, "review");
    let mut input = action(&conn, &id, "ready");
    input.feedback = Some("durable correction".into());
    begin(&conn, &input).unwrap();
    for _ in 0..260 {
        KanbanRepo::activity(&conn, &id, None, "progress", "working", json!({})).unwrap();
    }
    drop(conn);
    let conn = Connection::open(path).unwrap();
    let detail = KanbanRepo::detail(&conn, &id).unwrap().unwrap();
    assert_eq!(detail.activity.len(), 250);
    assert_eq!(detail.history.len(), 2);
    let prompt = continuation_prompt(&conn, &detail.task).unwrap();
    assert!(prompt.contains("durable correction") && prompt.contains("Previous report"));
}

#[test]
fn only_allowed_inactive_transitions_commit() {
    for source in ["ready", "blocked", "review", "done", "cancelled"] {
        for target in ["ready", "running", "blocked", "review", "done", "cancelled"] {
            let db = database();
            let conn = db.lock();
            let id = seed(&conn, source);
            let mut input = action(&conn, &id, target);
            input.resume_without_feedback = true;
            let allowed = source == target
                || ["ready", "running", "cancelled"].contains(&target)
                || source == "review" && target == "done";
            assert_eq!(
                begin(&conn, &input).is_ok(),
                allowed,
                "{source} -> {target}"
            );
            let expected = if !allowed || source == target {
                source
            } else if target == "running" {
                "ready"
            } else {
                target
            };
            assert_eq!(
                KanbanRepo::task(&conn, &id).unwrap().unwrap().status,
                expected
            );
        }
    }
}

#[test]
fn busy_queue_and_stale_snapshot_cannot_start_or_delete_new_run() {
    let db = database();
    let conn = db.lock();
    let active = seed(&conn, "running");
    let queued = seed(&conn, "ready");
    let stale = action(&conn, &queued, "delete");
    begin(&conn, &action(&conn, &queued, "running")).unwrap();
    assert!(claim_next_task(&conn).is_none());
    assert_eq!(
        KanbanRepo::task(&conn, &queued).unwrap().unwrap().status,
        "ready"
    );
    let run = RunStart {
        task: KanbanRepo::task(&conn, &active).unwrap().unwrap(),
        run_id: format!("run-{active}"),
        attempt: 1,
    };
    persist_cancelled_run(&conn, &run).unwrap();
    let next = claim_next_task(&conn).unwrap();
    assert_eq!(next.task.id, queued);
    assert!(begin(&conn, &stale)
        .unwrap_err()
        .to_string()
        .contains("changed"));
    assert!(run_owns_task(&conn, &queued, &next.run_id).unwrap());
}

#[test]
fn stop_failure_prevents_move_or_delete_and_retains_capacity() {
    for target in ["ready", "cancelled", "delete"] {
        let db = database();
        let conn = db.lock();
        let id = seed(&conn, "running");
        let mut input = action(&conn, &id, target);
        assert!(begin(&conn, &input).is_err());
        input.confirm_stop = true;
        let request = begin(&conn, &input).unwrap().unwrap();
        assert_eq!(
            KanbanRepo::task(&conn, &id).unwrap().unwrap().status,
            "running"
        );
        assert!(!finish(&conn, &input, &request).unwrap());
        assert!(claim_next_task(&conn).is_none());
        KanbanRepo::activity(
            &conn,
            &id,
            input.expected_run_id.as_deref(),
            "stop_failed",
            "synthetic shutdown failure",
            json!({}),
        )
        .unwrap();
        assert!(finish(&conn, &input, &request)
            .unwrap_err()
            .to_string()
            .contains("synthetic shutdown failure"));
        assert_eq!(
            KanbanRepo::task(&conn, &id).unwrap().unwrap().status,
            "running"
        );
    }
}

#[test]
fn confirmed_stop_requeues_without_overlapping_or_accepting_late_runs() {
    let db = database();
    let conn = db.lock();
    let id = seed(&conn, "running");
    let mut input = action(&conn, &id, "ready");
    input.confirm_stop = true;
    let request = begin(&conn, &input).unwrap().unwrap();
    let run = RunStart {
        task: KanbanRepo::task(&conn, &id).unwrap().unwrap(),
        run_id: input.expected_run_id.clone().unwrap(),
        attempt: 1,
    };
    persist_cancelled_run(&conn, &run).unwrap();
    finish(&conn, &input, &request).unwrap();
    let next = claim_next_task(&conn).unwrap();
    assert_ne!(next.run_id, run.run_id);
    assert!(!run_owns_task(&conn, &id, &run.run_id).unwrap());
    assert!(persist_run_outcome(&conn, &run, Ok(("old".into(), "late".into()))).is_err());
    assert!(run_owns_task(&conn, &id, &next.run_id).unwrap());
}

#[test]
fn deletion_removes_owned_history_and_rolls_back_storage_failure() {
    let db = database();
    let conn = db.lock();
    let id = seed(&conn, "review");
    let other = seed(&conn, "done");
    let mut resume = action(&conn, &id, "ready");
    resume.feedback = Some("keep this until deleted".into());
    begin(&conn, &resume).unwrap();
    let input = action(&conn, &id, "delete");
    conn.execute_batch("CREATE TRIGGER prevent_delete BEFORE DELETE ON kanban_tasks BEGIN SELECT RAISE(ABORT,'synthetic storage failure'); END").unwrap();
    assert!(begin(&conn, &input).is_err());
    assert_eq!(history(&conn, &id).unwrap().len(), 2);
    assert_eq!(
        KanbanRepo::detail(&conn, &id).unwrap().unwrap().runs.len(),
        1
    );
    conn.execute_batch("DROP TRIGGER prevent_delete").unwrap();
    begin(&conn, &input).unwrap();
    assert!(KanbanRepo::detail(&conn, &id).unwrap().is_none());
    for table in ["kanban_activity", "kanban_runs"] {
        assert_eq!(
            conn.query_row(
                &format!("SELECT count(*) FROM {table} WHERE task_id=?1"),
                [&id],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
    }
    assert!(!run_owns_task(&conn, &id, resume.expected_run_id.as_deref().unwrap()).unwrap());
    assert!(KanbanRepo::task(&conn, &other).unwrap().is_some());
    assert!(claim_next_task(&conn).is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn active_delete_waits_for_real_sidecar_shutdown() {
    let db = database();
    let id = seed(&db.lock(), "running");
    let mut input = action(&db.lock(), &id, "delete");
    input.confirm_stop = true;
    let run = RunStart {
        task: KanbanRepo::task(&db.lock(), &id).unwrap().unwrap(),
        run_id: input.expected_run_id.clone().unwrap(),
        attempt: 1,
    };
    let bridge=AgentBridge::new("python3".into(),vec!["-I".into(),"-u".into(),"-c".into(),"import json,os,sys,time; r=json.loads(sys.stdin.readline()); print(json.dumps({'id':r['id'],'type':'started','pid':os.getpid()}),flush=True); time.sleep(60)".into()]);
    let started = Arc::new(std::sync::atomic::AtomicI32::new(0));
    let sink = started.clone();
    let worker = async {
        let result = supervise_run(
            &bridge,
            Duration::from_secs(5),
            || stop_requested(&db.lock(), &run.run_id).unwrap(),
            async {
                bridge
                    .call_stream_ex("synthetic", json!({}), move |event| {
                        if let Some(pid) = event.get("pid").and_then(Value::as_i64) {
                            sink.store(pid as i32, Ordering::Release);
                        }
                        Ok(())
                    })
                    .await
                    .map_err(|e| e.to_string())?;
                Ok((String::new(), String::new()))
            },
        )
        .await;
        assert_eq!(result.unwrap_err(), "Task cancelled");
        let pid = started.load(Ordering::Acquire);
        assert!(pid > 0);
        assert_eq!(
            unsafe { libc::kill(pid, 0) },
            -1,
            "sidecar must be reaped before persisted cancellation"
        );
        assert_eq!(
            KanbanRepo::task(&db.lock(), &id).unwrap().unwrap().status,
            "running"
        );
        persist_cancelled_run(&db.lock(), &run).unwrap();
    };
    let deleting = async {
        while started.load(Ordering::Acquire) == 0 {
            tokio::task::yield_now().await;
        }
        perform(db.clone(), input, || {}).await.unwrap();
        assert!(KanbanRepo::task(&db.lock(), &id).unwrap().is_none());
    };
    tokio::join!(worker, deleting);
}

#[cfg(unix)]
#[tokio::test]
async fn transient_shutdown_failure_recovers_without_releasing_live_capacity() {
    use crate::bridge::FixtureStopFault;
    let db = database();
    let id = seed(&db.lock(), "running");
    seed(&db.lock(), "ready");
    let mut input = action(&db.lock(), &id, "cancelled");
    input.confirm_stop = true;
    let run = RunStart {
        task: KanbanRepo::task(&db.lock(), &id).unwrap().unwrap(),
        run_id: input.expected_run_id.clone().unwrap(),
        attempt: 1,
    };
    begin(&db.lock(), &input).unwrap();
    let bridge = AgentBridge::new("python3".into(), vec!["-I".into(), "-u".into(), "-c".into(), "import json,os,sys,time; r=json.loads(sys.stdin.readline()); print(json.dumps({'id':r['id'],'type':'done','result':os.getpid()}),flush=True); time.sleep(60)".into()]);
    let supervisor = bridge.supervisor();
    let pid = supervisor
        .call("synthetic", json!({}))
        .unwrap()
        .as_i64()
        .unwrap() as i32;
    supervisor
        .fixture_stop_fault(FixtureStopFault::SignalDenied)
        .unwrap();
    assert!(supervisor.try_shutdown_permanently().is_err());
    let retry = reconcile_cleanup(&bridge);
    tokio::pin!(retry);
    assert!(tokio::time::timeout(Duration::from_millis(40), &mut retry)
        .await
        .is_err());
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
    assert!(claim_next_task(&db.lock()).is_none());
    supervisor
        .fixture_stop_fault(FixtureStopFault::Clear)
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), retry)
        .await
        .unwrap();
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    persist_cancelled_run(&db.lock(), &run).unwrap();
    assert!(
        claim_next_task(&db.lock()).is_some(),
        "confirmed cleanup must release the queue"
    );
}
