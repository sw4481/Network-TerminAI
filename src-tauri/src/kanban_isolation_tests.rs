use super::*;

fn synthetic_bridge() -> AgentBridge {
    let python = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join(if cfg!(windows) {
            "sidecar/.venv/Scripts/python.exe"
        } else {
            "sidecar/.venv/bin/python"
        });
    AgentBridge::new(
        python.to_string_lossy().into_owned(),
        vec![
            "-I".into(),
            "-u".into(),
            "-c".into(),
            r#"
import json, os, sys, time
for line in sys.stdin:
    request = json.loads(line)
    identifier, method = request['id'], request['method']
    if method == 'blocked_sandbox':
        import threading
        from ccie_sidecar.agents import code_exec
        code_exec._cancel_grace_seconds = lambda: 0.02
        code_exec._recycle_delay_seconds = lambda: 0.02
        with open(request['params']['effect_marker'], 'a') as marker:
            marker.write('synthetic effect\n')
        worker = threading.Thread(target=lambda: code_exec._execute_code_with_timeout(
            'import time; time.sleep(150)', {}, timeout=0.05))
        worker.start()
        worker.join()
        while True:
            time.sleep(0.01)
    if method in ('silent', 'stream'):
        print(json.dumps({'id': identifier, 'type': 'started', 'pid': os.getpid()}), flush=True)
        while True:
            if method == 'stream':
                print(json.dumps({'id': identifier, 'type': 'token', 'data': '.'}), flush=True)
            time.sleep(0.01)
    print(json.dumps({'id': identifier, 'type': 'done', 'result': os.getpid()}), flush=True)
"#
            .into(),
        ],
    )
}

#[tokio::test]
async fn dedicated_child_failure_leaves_shared_child_alive() {
    let shared = synthetic_bridge();
    let pid = shared
        .call_stream_ex("echo", json!({}), |_| Ok(()))
        .await
        .unwrap();
    let isolated = shared.isolated();
    let child_pid = isolated
        .call_stream_ex("echo", json!({}), |_| Ok(()))
        .await
        .unwrap();
    assert_ne!(pid, child_pid);
    let directory = tempfile::tempdir().unwrap();
    let marker = directory.path().join("effect.txt");
    let result = supervise_run(&isolated, Duration::from_secs(5), || false, async {
        isolated
            .call_stream_ex("blocked_sandbox", json!({"effect_marker": marker}), |_| {
                Ok(())
            })
            .await
            .map_err(|e| e.to_string())?;
        Ok((String::new(), String::new()))
    })
    .await;
    assert!(result.unwrap_err().contains("75"));
    assert_eq!(
        std::fs::read_to_string(marker).unwrap(),
        "synthetic effect\n"
    );
    assert_eq!(
        shared
            .call_stream_ex("echo", json!({}), |_| Ok(()))
            .await
            .unwrap(),
        pid
    );
    assert!(isolated
        .call_stream_ex("echo", json!({}), |_| Ok(()))
        .await
        .is_err());
    shared.stop();
}

#[tokio::test]
async fn wall_clock_deadline_is_not_extended_by_silence_or_streamed_events() {
    for method in ["silent", "stream"] {
        let bridge = synthetic_bridge();
        let pid = Arc::new(std::sync::atomic::AtomicI32::new(0));
        let sink = pid.clone();
        let started = std::time::Instant::now();
        let result = supervise_run(&bridge, Duration::from_millis(300), || false, async {
            bridge
                .call_stream_ex(method, json!({}), move |event| {
                    if let Some(value) = event.get("pid").and_then(Value::as_i64) {
                        sink.store(value as i32, Ordering::Release);
                    }
                    Ok(())
                })
                .await
                .map_err(|e| e.to_string())?;
            Ok((String::new(), String::new()))
        })
        .await;
        assert!(result.unwrap_err().contains("wall-clock"));
        assert!(started.elapsed() < Duration::from_secs(3));
        let pid = pid.load(Ordering::Acquire);
        assert!(pid > 0, "synthetic request must be dispatched");
        #[cfg(unix)]
        assert_eq!(
            unsafe { libc::kill(pid, 0) },
            -1,
            "owned child must be reaped"
        );
    }
}

#[tokio::test]
async fn silent_run_observes_cancellation_and_future_drop_seals_owner() {
    let bridge = synthetic_bridge();
    let dispatched = Arc::new(AtomicBool::new(false));
    let sink = dispatched.clone();
    let result = supervise_run(
        &bridge,
        Duration::from_secs(3),
        || dispatched.load(Ordering::Acquire),
        async {
            bridge
                .call_stream_ex("silent", json!({}), move |_| {
                    sink.store(true, Ordering::Release);
                    Ok(())
                })
                .await
                .map_err(|e| e.to_string())?;
            Ok((String::new(), String::new()))
        },
    )
    .await;
    assert_eq!(result.unwrap_err(), "Task cancelled");
    assert!(bridge
        .call_stream_ex("echo", json!({}), |_| Ok(()))
        .await
        .is_err());

    let bridge = synthetic_bridge();
    let run = supervise_run(&bridge, Duration::from_secs(3), || false, async {
        bridge
            .call_stream_ex("silent", json!({}), |_| Ok(()))
            .await
            .map_err(|e| e.to_string())?;
        Ok((String::new(), String::new()))
    });
    assert!(tokio::time::timeout(Duration::from_millis(200), run)
        .await
        .is_err());
    assert!(bridge
        .call_stream_ex("echo", json!({}), |_| Ok(()))
        .await
        .is_err());
}

#[test]
fn interrupted_task_is_blocked_without_replaying_uncertain_effects() {
    let database = crate::database::Database::new_in_memory().unwrap();
    let conn = database.conn();
    conn.execute(
        "INSERT INTO kanban_tasks (id,title,status) VALUES ('task','Synthetic task','running')",
        [],
    )
    .unwrap();
    conn.execute("INSERT INTO kanban_runs (id,task_id,generation,attempt,status) VALUES ('run','task',0,1,'running')", []).unwrap();
    recover_interrupted_tasks(conn);
    let detail = KanbanRepo::detail(conn, "task").unwrap().unwrap();
    assert_eq!(detail.task.status, "blocked");
    assert!(detail.task.result.unwrap().contains("may have completed"));
    assert_eq!(detail.runs.len(), 1);
    assert_eq!(detail.runs[0].status, "failed");
    recover_interrupted_tasks(conn);
    assert_eq!(
        KanbanRepo::detail(conn, "task")
            .unwrap()
            .unwrap()
            .runs
            .len(),
        1
    );
    assert_eq!(KanbanRepo::retry(conn, "task").unwrap(), 1);
    assert_eq!(
        KanbanRepo::task(conn, "task").unwrap().unwrap().status,
        "ready"
    );
}
