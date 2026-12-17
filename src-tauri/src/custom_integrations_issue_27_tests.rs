use super::*;
use crate::{commands::AppState, vault::InMemoryKeyringStore};

fn document(origin: &str) -> Value {
    json!({"name":"inventory.json","text":json!({"openapi":"3.1.0","info":{"title":"Canonical source Inventory","version":"1"},
        "servers":[{"url":origin}],"components":{"securitySchemes":{"login":{"type":"http","scheme":"basic"}}},"security":[{"login":[]}],
        "paths": {
            "/inventory": {"parameters":[
                {"in":"header","name":"X-Tenant","required":true,"schema":{"type":"string","default":"blue-team","enum":["blue-team","green-team"]}},
                {"in":"query","name":"tenant","required":true,"schema":{"type":"string","default":"blue-team","enum":["blue-team","green-team"]}},
                {"in":"query","name":"include_inactive","schema":{"type":"boolean","default":false,"enum":[false,true]}}
            ],"get":{"operationId":"list_inventory"}},
            "/admin/reset":{"post":{"operationId":"admin_reset"}}
        }}).to_string()})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn source_only_turn_uses_the_shared_trusted_request_without_changing_catalog_scope() {
    let (state, directory) = fixture();
    let result = builder::build(
        &state,
        None,
        None,
        "   ".into(),
        vec![document("https://native-authority-only.invalid")],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(result["status"], "completed");
    assert_eq!(result["record"]["builder"]["messages"][0]["content"], "Create an agent for all documented REST operations in the supplied specifications; ask for missing details.");
    assert_eq!(
        result["definition"]["operations"].as_array().unwrap().len(),
        2
    );
    assert_eq!(result["definition"]["fields"].as_array().unwrap().len(), 3);
    assert!(result["definition"]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|op| op["id"] == "admin_reset"));
    assert!(result["definition"]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .all(|op| op["read_only"] == false));
    assert_eq!(result["record"]["active"], Value::Null);
    assert_eq!(result["record"]["configured"], false);
    assert_eq!(result["record"]["tested"], false);
    observed_model(directory.path(), "__source_only_builder__").await;
    assert!(
        builder::build(&state, None, None, String::new(), vec![], vec![])
            .await
            .is_err()
    );
    let observations =
        std::fs::read_to_string(directory.path().join("model-observations.jsonl")).unwrap();
    assert_eq!(
        observations.lines().count(),
        1,
        "empty request without sources must not invoke a model"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn retry_reconciles_saved_replacement_sources_and_preserves_proven_read_review() {
    let (state, directory) = fixture();
    let a = builder::build(
        &state,
        None,
        None,
        "__questions_builder__".into(),
        vec![document("https://source-a.example.test")],
        vec![],
    )
    .await
    .unwrap();
    let id = a["record"]["id"].as_str().unwrap().to_owned();
    let invalid_b = json!({"name":"replacement-b.yaml","text":"not an OpenAPI document"});
    let failed = builder::build(
        &state,
        Some(id.clone()),
        None,
        "__questions_builder__".into(),
        vec![invalid_b.clone()],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["definition"], a["definition"]);
    let retry = builder::build(
        &state,
        Some(id.clone()),
        None,
        "__questions_builder__".into(),
        vec![],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(
        retry["status"], "failed",
        "saved invalid B cannot be represented by a successful turn over stale A"
    );
    assert_eq!(retry["record"]["builder"]["documents"], json!([invalid_b]));
    assert_eq!(
        std::fs::read_to_string(directory.path().join("model-observations.jsonl"))
            .unwrap()
            .lines()
            .count(),
        1,
        "invalid replacement-source retries must not invoke a model over A"
    );
    let mut b = document("https://source-b.example.test/v2");
    let mut api: Value = serde_json::from_str(b["text"].as_str().unwrap()).unwrap();
    api["paths"] = json!({"/only-b":{"get":{"operationId":"only_B"}}});
    b["name"] = json!("replacement-b.json");
    b["text"] = json!(api.to_string());
    let provider_failed = builder::build(
        &state,
        Some(id.clone()),
        None,
        "__fail_builder__".into(),
        vec![b.clone()],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(provider_failed["status"], "failed");
    assert_eq!(
        provider_failed["definition"]["operations"][0]["id"],
        "only_B"
    );
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let mut reviewed_b = provider_failed["definition"].clone();
    reviewed_b["operations"][0]["read_only"] = json!(true);
    rt.save(Some(id.clone()), reviewed_b).unwrap();
    let retried_b = builder::build(
        &state,
        Some(id),
        None,
        "__questions_builder__".into(),
        vec![],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(retried_b["status"], "completed");
    assert_eq!(
        retried_b["definition"]["operations"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(retried_b["definition"]["operations"][0]["id"], "only_B");
    assert_eq!(retried_b["definition"]["operations"][0]["read_only"], true, "proven source/catalog identity must not cause unnecessary re-import and erase explicit native review");
    assert_eq!(retried_b["record"]["builder"]["documents"], json!([b]));
    assert_ne!(
        retried_b["record"]["builder"]["canonical_documents_digest"],
        a["record"]["builder"]["canonical_documents_digest"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn unanswered_questions_survive_failure_and_cancellation_until_success_explicitly_clears_them(
) {
    let (state, directory) = fixture();
    let state = Arc::new(state);
    let first = builder::build(
        &state,
        None,
        None,
        "__questions_builder__".into(),
        vec![document("https://questions.example.test")],
        vec![],
    )
    .await
    .unwrap();
    let id = first["record"]["id"].as_str().unwrap().to_owned();
    let questions = first["questions"].clone();
    assert_eq!(questions.as_array().unwrap().len(), 2);
    let failed = builder::build(
        &state,
        Some(id.clone()),
        None,
        "__fail_builder__".into(),
        vec![],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(failed["status"], "failed");
    assert_eq!(
        failed["questions"], questions,
        "provider failure must not erase unanswered questions"
    );
    let job = uuid::Uuid::new_v4().to_string();
    let run_state = state.clone();
    let run_id = id.clone();
    let run_job = job.clone();
    let pending = tokio::spawn(async move {
        builder::build(
            &run_state,
            Some(run_id),
            Some(run_job),
            "__slow_builder__".into(),
            vec![],
            vec![],
        )
        .await
    });
    observed_model(directory.path(), "__slow_builder__").await;
    builder::status(&state, &job, true).unwrap();
    let cancelled = tokio::time::timeout(Duration::from_secs(3), async {
        settled_result(&state, pending.await.unwrap().unwrap()).await
    })
    .await
    .unwrap();
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["questions"], questions);
    let reopened = builder::list(&state)
        .unwrap()
        .into_iter()
        .find(|r| r.id == id)
        .unwrap();
    assert_eq!(reopened.builder.as_ref().unwrap()["questions"], questions);
    let cleared = builder::build(
        &state,
        Some(id),
        None,
        "__clear_questions_builder__".into(),
        vec![],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(
        cleared["status"], "completed",
        "external configured model verifies current_metadata contained the outstanding questions"
    );
    assert_eq!(cleared["questions"], json!([]));
    assert_eq!(
        cleared["definition"]["operations"],
        first["definition"]["operations"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn cancelling_during_import_never_revives_progress_or_commits_a_replacement_source() {
    let (state, directory) = fixture();
    let state = Arc::new(state);
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let original = rt
        .save(
            None,
            import_openapi_documents(&[document("https://original.example.test")]).unwrap(),
        )
        .unwrap();
    let mut replacement = document("https://replacement.example.test");
    let mut api: Value = serde_json::from_str(replacement["text"].as_str().unwrap()).unwrap();
    api["info"]["x-padding"] = json!("bounded source padding ".repeat(80000));
    replacement["text"] = json!(api.to_string());
    assert!(replacement["text"].as_str().unwrap().len() < 2 * 1024 * 1024);
    let job = uuid::Uuid::new_v4().to_string();
    let run_state = state.clone();
    let id = original.id.clone();
    let run_job = job.clone();
    let pending = tokio::spawn(async move {
        builder::build(
            &run_state,
            Some(id),
            Some(run_job),
            "__questions_builder__".into(),
            vec![replacement],
            vec![],
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let p = builder::status(&state, &job, false).unwrap();
            if p["phase"] == "importing" && p["record"].is_null() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    let db = state.db.clone();
    let (locked, ready) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let storage = std::thread::spawn(move || {
        let _held = db.lock();
        let _ = locked.send(());
        let _ = wait.recv();
    });
    ready.await.unwrap();
    let before = builder::status(&state, &job, false).unwrap();
    let cancelled = builder::status(&state, &job, true).unwrap();
    let polled = builder::status(&state, &job, false).unwrap();
    release.send(()).unwrap();
    storage.join().unwrap();
    assert_eq!(
        before["phase"], "importing",
        "real bounded parsing/storage contention keeps the public job before record publication"
    );
    assert!(["cancelled", "cleanup_pending"].contains(&cancelled["status"].as_str().unwrap()));
    assert!(
        ["cancelled", "cleanup_pending"].contains(&polled["status"].as_str().unwrap()),
        "cancellation intent must remain monotonic on later polls: {polled}"
    );
    let result = pending.await.unwrap().unwrap();
    assert_eq!(result["status"], "cancelled");
    assert_eq!(result["record"]["revision"], original.revision);
    assert_eq!(result["definition"], original.draft);
    assert!(!directory.path().join("model-observations.jsonl").exists());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn refused_or_unreapable_private_process_cleanup_remains_owned_and_nonterminal() {
    use crate::bridge::FixtureStopFault as Fault;
    for fault in [Fault::SignalDenied, Fault::ReapDeadline, Fault::WaitLost] {
        let (state, directory) = fixture();
        let state = Arc::new(state);
        let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
        let id = rt
            .save(
                None,
                import_openapi_documents(&[document("https://cleanup.example.test")]).unwrap(),
            )
            .unwrap()
            .id;
        let job = uuid::Uuid::new_v4().to_string();
        let run_state = state.clone();
        let run_id = id.clone();
        let run_job = job.clone();
        let pending = tokio::spawn(async move {
            builder::build(
                &run_state,
                Some(run_id),
                Some(run_job),
                "__slow_builder__".into(),
                vec![],
                vec![],
            )
            .await
        });
        let pid = observed_model(directory.path(), "__slow_builder__").await;
        let owned = builder::process_boundary_fixture(&state, &job).unwrap();
        assert_eq!(owned.fixture_stop_fault(fault).unwrap(), pid as u32);
        let cancellation = builder::status(&state, &job, true).unwrap();
        let result = tokio::time::timeout(Duration::from_secs(3), pending)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let progress = builder::status(&state, &job, false).unwrap();
        let still_alive = unsafe { libc::kill(pid, 0) } == 0;
        owned.fixture_stop_fault(Fault::Clear).unwrap();
        let retry = if matches!(fault, Fault::WaitLost) {
            let before = builder::status(&state, &job, false).unwrap();
            owned.fixture_stop_fault(Fault::ReapFixture).unwrap();
            let after = builder::status(&state, &job, false).unwrap();
            // Dispose only the physically reaped fixture; never reset the production authority latch.
            if builder::release_reaped_process_fixture(&state, &job).is_err() {
                owned
                    .fixture_stop_fault(Fault::DisposeReapedFixture)
                    .unwrap();
            }
            assert_eq!(before["status"], after["status"]);
            after
        } else {
            let mut last = builder::status(&state, &job, false).unwrap();
            for _ in 0..20 {
                if last["status"] == "cancelled" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
                last = builder::status(&state, &job, false).unwrap();
            }
            let native_reaped = unsafe { libc::kill(pid, 0) } != 0;
            owned.try_shutdown_permanently().unwrap(); // Exact owned-child safety cleanup for the unfixed RED.
            assert!(
                native_reaped,
                "only native status retries, not fixture cleanup, must confirm the reap"
            );
            last
        };
        assert_eq!(
            cancellation["status"], "cleanup_pending",
            "signal/wait failure must not acknowledge a stopped process"
        );
        assert_eq!(result["status"], "cleanup_pending");
        assert_eq!(progress["status"], "cleanup_pending");
        assert!(progress["record"].is_null());
        assert!(still_alive);
        assert_eq!(
            retry["status"],
            if matches!(fault, Fault::WaitLost) {
                "cleanup_pending"
            } else {
                "cancelled"
            }
        );
        let record = rt.list().unwrap().into_iter().find(|r| r.id == id).unwrap();
        assert_ne!(record.draft["name"], "Tenant Inventory");
        assert!(!record.enabled);
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn metadata_waiting_for_reap_is_not_applied_and_cancel_or_newer_draft_wins_on_retry() {
    use crate::bridge::FixtureStopFault as Fault;
    for cancel in [false, true] {
        let (state, directory) = fixture();
        let state = Arc::new(state);
        let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
        let id = rt
            .save(
                None,
                import_openapi_documents(&[document("https://finishing.example.test")]).unwrap(),
            )
            .unwrap()
            .id;
        let job = uuid::Uuid::new_v4().to_string();
        let run_state = state.clone();
        let run_id = id.clone();
        let run_job = job.clone();
        let pending = tokio::spawn(async move {
            builder::build(
                &run_state,
                Some(run_id),
                Some(run_job),
                "__late_builder__".into(),
                vec![],
                vec![],
            )
            .await
        });
        let pid = observed_model(directory.path(), "__late_builder__").await;
        let owned = builder::process_boundary_fixture(&state, &job).unwrap();
        owned.fixture_stop_fault(Fault::SignalDenied).unwrap();
        let before = rt
            .list()
            .unwrap()
            .into_iter()
            .find(|r| r.id == id)
            .unwrap()
            .draft;
        let result = pending.await.unwrap().unwrap();
        let retained = builder::status(&state, &job, false).unwrap();
        let still_alive = unsafe { libc::kill(pid, 0) } == 0;
        let expected = if cancel {
            let intent = builder::status(&state, &job, true).unwrap();
            assert_eq!(intent["status"], "cleanup_pending");
            before.clone()
        } else {
            let mut edited = rt
                .list()
                .unwrap()
                .into_iter()
                .find(|r| r.id == id)
                .unwrap()
                .draft;
            edited["instructions"] = json!("Newer user metadata while private cleanup is pending");
            rt.save(Some(id.clone()), edited).unwrap().draft
        };
        owned.fixture_stop_fault(Fault::Clear).unwrap();
        let mut final_status = builder::status(&state, &job, false).unwrap();
        for _ in 0..30 {
            if final_status["status"] != "cleanup_pending" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            final_status = builder::status(&state, &job, false).unwrap();
        }
        let reaped_by_native = unsafe { libc::kill(pid, 0) } != 0;
        owned.try_shutdown_permanently().unwrap();
        assert_eq!(
            result["status"], "cleanup_pending",
            "a model response is not confirmed process cleanup"
        );
        assert_eq!(
            result["definition"], before,
            "metadata cannot apply before actual private-process reap"
        );
        assert_eq!(retained["phase"], "finishing");
        assert!(retained["record"].is_null());
        assert!(still_alive && reaped_by_native);
        assert_eq!(
            final_status["status"],
            if cancel { "cancelled" } else { "obsolete" }
        );
        let record = rt.list().unwrap().into_iter().find(|r| r.id == id).unwrap();
        assert_eq!(record.draft, expected);
        assert_ne!(record.draft["name"], "Tenant Inventory");
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn aborted_request_retains_its_unconfirmed_child_until_a_public_cleanup_retry_reaps_it() {
    use crate::bridge::FixtureStopFault as Fault;
    let (state, directory) = fixture();
    let state = Arc::new(state);
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let id = rt
        .save(
            None,
            import_openapi_documents(&[document("https://aborted.example.test")]).unwrap(),
        )
        .unwrap()
        .id;
    let job = uuid::Uuid::new_v4().to_string();
    let run_state = state.clone();
    let run_id = id.clone();
    let run_job = job.clone();
    let pending = tokio::spawn(async move {
        builder::build(
            &run_state,
            Some(run_id),
            Some(run_job),
            "__slow_builder__".into(),
            vec![],
            vec![],
        )
        .await
    });
    let pid = observed_model(directory.path(), "__slow_builder__").await;
    let owned = builder::process_boundary_fixture(&state, &job).unwrap();
    owned.fixture_stop_fault(Fault::SignalDenied).unwrap();
    pending.abort();
    assert!(pending.await.unwrap_err().is_cancelled());
    let progress = builder::status(&state, &job, false).unwrap();
    let alive = unsafe { libc::kill(pid, 0) } == 0;
    let reopened = builder::list(&state)
        .unwrap()
        .into_iter()
        .find(|r| r.id == id)
        .unwrap();
    owned.fixture_stop_fault(Fault::Clear).unwrap();
    let mut final_status = builder::status(&state, &job, false).unwrap();
    for _ in 0..30 {
        if final_status["status"] != "cleanup_pending" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        final_status = builder::status(&state, &job, false).unwrap();
    }
    let reaped_by_native = unsafe { libc::kill(pid, 0) } != 0;
    owned.try_shutdown_permanently().unwrap();
    assert_eq!(progress["status"], "cleanup_pending");
    assert_eq!(progress["phase"], "cancelling");
    assert!(progress["record"].is_null());
    assert_eq!(
        reopened.builder.as_ref().unwrap()["status"],
        "cleanup_pending"
    );
    assert!(alive && reaped_by_native);
    assert_eq!(final_status["status"], "interrupted");
    assert!(final_status["record"]["active"].is_null());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn acknowledged_cancel_while_metadata_write_waits_for_sqlite_cannot_commit_the_candidate() {
    use crate::bridge::FixtureStopFault as Fault;
    let (state, directory) = fixture();
    let state = Arc::new(state);
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    {
        let db = state.db.lock();
        db.pragma_update(None, "journal_mode", "WAL").unwrap();
        db.busy_timeout(Duration::from_secs(3)).unwrap();
    }
    let id = rt
        .save(
            None,
            import_openapi_documents(&[document("https://sql-cancel.example.test")]).unwrap(),
        )
        .unwrap()
        .id;
    let job = uuid::Uuid::new_v4().to_string();
    let run_state = state.clone();
    let run_id = id.clone();
    let run_job = job.clone();
    let pending = tokio::spawn(async move {
        builder::build(
            &run_state,
            Some(run_id),
            Some(run_job),
            "__late_builder__".into(),
            vec![],
            vec![],
        )
        .await
    });
    let pid = observed_model(directory.path(), "__late_builder__").await;
    let owned = builder::process_boundary_fixture(&state, &job).unwrap();
    owned.fixture_stop_fault(Fault::SignalDenied).unwrap();
    let before = rt.list().unwrap().into_iter().find(|r| r.id == id).unwrap();
    let ready = pending.await.unwrap().unwrap();
    assert_eq!(ready["status"], "cleanup_pending");
    let writer = Connection::open(directory.path().join("sessions.db")).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    owned.fixture_stop_fault(Fault::Clear).unwrap();
    let poll_state = state.clone();
    let poll_job = job.clone();
    let publishing =
        tokio::task::spawn_blocking(move || builder::status(&poll_state, &poll_job, false));
    tokio::time::timeout(Duration::from_secs(2), async {
        let mut busy_since = None;
        loop {
            if unsafe { libc::kill(pid, 0) } != 0 && state.db.try_lock().is_none() {
                if busy_since.is_none() {
                    busy_since = Some(Instant::now());
                }
                if busy_since.unwrap().elapsed() > Duration::from_millis(40) {
                    break;
                }
            } else {
                busy_since = None;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("confirmed-reaped worker must reach the actual contended SQLite admission boundary");
    let cancelled = builder::status(&state, &job, true).unwrap();
    writer.execute_batch("ROLLBACK").unwrap();
    let finalized = publishing.await.unwrap().unwrap();
    let finalized = settled_result(&state, finalized).await;
    owned.try_shutdown_permanently().unwrap();
    assert_eq!(cancelled["status"], "cleanup_pending");
    assert_eq!(cancelled["phase"], "cancelling");
    assert_eq!(finalized["status"],"cancelled","cancel acknowledged while the database was unavailable must win at actual metadata CAS admission");
    let after = rt.list().unwrap().into_iter().find(|r| r.id == id).unwrap();
    assert_eq!(after.draft, before.draft);
    assert_eq!(after.revision, before.revision);
}

#[cfg(unix)]
struct CleanupSqlTrace {
    events: Mutex<Vec<&'static str>>,
    a_once: AtomicBool,
    b_once: AtomicBool,
    a_ready: std::sync::mpsc::Sender<()>,
    a_go: Mutex<std::sync::mpsc::Receiver<()>>,
    b_ready: std::sync::mpsc::Sender<()>,
    b_go: Mutex<std::sync::mpsc::Receiver<()>>,
}
#[cfg(unix)]
unsafe extern "C" fn cleanup_sql_trace(
    mask: u32,
    context: *mut std::ffi::c_void,
    statement: *mut std::ffi::c_void,
    _detail: *mut std::ffi::c_void,
) -> i32 {
    use rusqlite::ffi;
    if context.is_null() || statement.is_null() {
        return 0;
    }
    let trace = unsafe { &*(context as *const CleanupSqlTrace) };
    let sql = unsafe { ffi::sqlite3_sql(statement as *mut ffi::sqlite3_stmt) };
    if sql.is_null() {
        return 0;
    }
    let sql = unsafe { std::ffi::CStr::from_ptr(sql) }.to_string_lossy();
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("");
    if mask == ffi::SQLITE_TRACE_PROFILE as u32
        && sql.starts_with("SELECT state_json FROM custom_integrations")
    {
        if name == "cleanup-publisher-A" && !trace.a_once.swap(true, Ordering::SeqCst) {
            trace.events.lock().push("A_READ");
            let _ = trace.a_ready.send(());
            let _ = trace.a_go.lock().recv_timeout(Duration::from_secs(4));
        }
        if name == "cleanup-finisher-B" && !trace.b_once.swap(true, Ordering::SeqCst) {
            trace.events.lock().push("B_READ");
            let _ = trace.b_ready.send(());
            let _ = trace.b_go.lock().recv_timeout(Duration::from_secs(4));
        }
    }
    if mask == ffi::SQLITE_TRACE_STMT as u32 && sql.starts_with("UPDATE custom_integrations") {
        if name == "cleanup-publisher-A" {
            trace.events.lock().push("A_WRITE");
        }
        if name == "cleanup-finisher-B" {
            trace.events.lock().push("B_WRITE");
        }
    }
    0
}
#[cfg(unix)]
struct CleanupSqlTraceOwner {
    db: Arc<Mutex<Connection>>,
    state: Box<CleanupSqlTrace>,
}
#[cfg(unix)]
impl Drop for CleanupSqlTraceOwner {
    fn drop(&mut self) {
        unsafe {
            rusqlite::ffi::sqlite3_trace_v2(self.db.lock().handle(), 0, None, std::ptr::null_mut());
        }
    }
}
#[cfg(unix)]
struct ExactFixtureCleanup(Arc<crate::bridge::SidecarSupervisor>);
#[cfg(unix)]
impl Drop for ExactFixtureCleanup {
    fn drop(&mut self) {
        let _ = self
            .0
            .fixture_stop_fault(crate::bridge::FixtureStopFault::Clear);
        let _ = self.0.try_shutdown_permanently();
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn stale_failed_cleanup_publication_cannot_obsolete_a_valid_result_during_successful_retry() {
    use crate::bridge::FixtureStopFault as Fault;
    let (state, directory) = fixture();
    let state = Arc::new(state);
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let mut docs = Vec::new();
    for n in 0..4 {
        let mut doc = document("https://bookkeeping.example.test");
        let mut api: Value = serde_json::from_str(doc["text"].as_str().unwrap()).unwrap();
        api["info"]["x-padding"] = json!("bounded persisted source ".repeat(45000));
        doc["name"] = json!(format!("source-{n}.json"));
        doc["text"] = json!(api.to_string());
        docs.push(doc);
    }
    let id = rt
        .save(None, import_openapi_documents(&docs).unwrap())
        .unwrap()
        .id;
    let job = uuid::Uuid::new_v4().to_string();
    let run_state = state.clone();
    let run_id = id.clone();
    let run_job = job.clone();
    let publisher = std::thread::Builder::new()
        .name("cleanup-publisher-A".into())
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(builder::build(
                    &run_state,
                    Some(run_id),
                    Some(run_job),
                    "__late_builder__".into(),
                    docs,
                    vec![],
                ))
        })
        .unwrap();
    let pid = observed_model(directory.path(), "__late_builder__").await;
    let owned = builder::process_boundary_fixture(&state, &job).unwrap();
    owned.fixture_stop_fault(Fault::SignalDenied).unwrap();
    let _child_cleanup = ExactFixtureCleanup(owned.clone());
    let (a_ready, a_seen) = std::sync::mpsc::channel();
    let (a_release, a_go) = std::sync::mpsc::channel();
    let (b_ready, b_seen) = std::sync::mpsc::channel();
    let (b_release, b_go) = std::sync::mpsc::channel();
    let mut trace = CleanupSqlTraceOwner {
        db: state.db.clone(),
        state: Box::new(CleanupSqlTrace {
            events: Mutex::new(Vec::new()),
            a_once: AtomicBool::new(false),
            b_once: AtomicBool::new(false),
            a_ready,
            a_go: Mutex::new(a_go),
            b_ready,
            b_go: Mutex::new(b_go),
        }),
    };
    unsafe {
        assert_eq!(
            rusqlite::ffi::sqlite3_trace_v2(
                trace.db.lock().handle(),
                (rusqlite::ffi::SQLITE_TRACE_STMT | rusqlite::ffi::SQLITE_TRACE_PROFILE) as u32,
                Some(cleanup_sql_trace),
                (&mut *trace.state as *mut CleanupSqlTrace).cast()
            ),
            rusqlite::ffi::SQLITE_OK
        );
    }
    tokio::task::spawn_blocking(move || a_seen.recv_timeout(Duration::from_secs(10)))
        .await
        .unwrap()
        .expect("failed cleanup must reach the actual SQLite read boundary");
    owned.fixture_stop_fault(Fault::Clear).unwrap();
    let finish_state = state.clone();
    let finish_job = job.clone();
    let finisher = std::thread::Builder::new()
        .name("cleanup-finisher-B".into())
        .spawn(move || builder::status(&finish_state, &finish_job, false))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while unsafe { libc::kill(pid, 0) } == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
    a_release.send(()).unwrap();
    tokio::task::spawn_blocking(move || b_seen.recv_timeout(Duration::from_secs(4)))
        .await
        .unwrap()
        .expect("successful cleanup must read before the earlier publisher can write");
    // Deliberate external SQLite I/O delay, not a model or private-method mock.
    tokio::time::sleep(Duration::from_millis(150)).await;
    b_release.send(()).unwrap();
    let b = tokio::task::spawn_blocking(move || finisher.join().unwrap())
        .await
        .unwrap()
        .unwrap();
    let _a = tokio::task::spawn_blocking(move || publisher.join().unwrap())
        .await
        .unwrap()
        .unwrap();
    let events = trace.state.events.lock().clone();
    if let Some(a_write) = events.iter().position(|e| *e == "A_WRITE") {
        assert!(
            events.iter().position(|e| *e == "B_READ").unwrap() < a_write
                && a_write < events.iter().position(|e| *e == "B_WRITE").unwrap(),
            "fixture must establish the stale publication interleaving: {events:?}"
        );
    }
    assert_eq!(b["status"],"completed","only this job's intermediate bookkeeping changed; a valid candidate must not become obsolete: {events:?}");
    assert_eq!(
        events.iter().filter(|e| **e == "B_WRITE").count(),
        1,
        "candidate must be committed exactly once"
    );
    let record = rt.list().unwrap().into_iter().find(|r| r.id == id).unwrap();
    assert_eq!(record.draft["name"], "Tenant Inventory");
    assert_eq!(record.builder.as_ref().unwrap()["status"], "completed");
    assert_ne!(unsafe { libc::kill(pid, 0) }, 0);
}

#[cfg(unix)]
fn reader_fixture() -> (AppState, tempfile::TempDir) {
    let (mut state, directory) = fixture();
    // Startup's unused keyring managers retain WAL connections. Give this public
    // Builder/storage boundary its own real, migrated rollback-journal database.
    state.db = Arc::new(Mutex::new(
        crate::db::open_and_migrate(&directory.path().join("rollback.db")).unwrap(),
    ));
    (state, directory)
}
#[cfg(unix)]
fn shared_sqlite_reader(directory: &std::path::Path) -> Connection {
    let reader = Connection::open(directory.join("rollback.db")).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let _: String = reader
        .query_row(
            "SELECT state_json FROM custom_integrations LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let mode: String = reader
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    let other = Connection::open(directory.join("rollback.db")).unwrap();
    other.busy_timeout(Duration::ZERO).unwrap();
    assert!(
        other.execute_batch("BEGIN EXCLUSIVE").is_err(),
        "fixture must hold a real rollback-journal shared read lock: mode={mode}, autocommit={}",
        reader.is_autocommit()
    );
    reader
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn rollback_journal_reader_never_blocks_builder_control_or_admits_cancelled_source_or_metadata(
) {
    use crate::bridge::FixtureStopFault as Fault;
    for source in [true, false] {
        let (state, directory) = reader_fixture();
        let state = Arc::new(state);
        let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
        {
            let db = state.db.lock();
            db.pragma_update(None, "journal_mode", "DELETE").unwrap();
            db.busy_timeout(Duration::from_secs(3)).unwrap();
        }
        let original = rt
            .save(
                None,
                import_openapi_documents(&[document("https://reader-original.example.test")])
                    .unwrap(),
            )
            .unwrap();
        let job = uuid::Uuid::new_v4().to_string();
        let run_state = state.clone();
        let id = original.id.clone();
        let run_job = job.clone();
        let mut owned = None;
        let before;
        let reader;
        let publishing;
        if source {
            before = original.clone();
            reader = shared_sqlite_reader(directory.path());
            let docs = vec![document("https://reader-replacement.example.test")];
            publishing = tokio::spawn(async move {
                builder::build(
                    &run_state,
                    Some(id),
                    Some(run_job),
                    "__questions_builder__".into(),
                    docs,
                    vec![],
                )
                .await
            });
        } else {
            let pending = tokio::spawn(async move {
                builder::build(
                    &run_state,
                    Some(id),
                    Some(run_job),
                    "__late_builder__".into(),
                    vec![],
                    vec![],
                )
                .await
            });
            observed_model(directory.path(), "__late_builder__").await;
            let owner = builder::process_boundary_fixture(&state, &job).unwrap();
            owner.fixture_stop_fault(Fault::SignalDenied).unwrap();
            assert_eq!(pending.await.unwrap().unwrap()["status"], "cleanup_pending");
            before = rt
                .list()
                .unwrap()
                .into_iter()
                .find(|r| r.id == original.id)
                .unwrap();
            reader = shared_sqlite_reader(directory.path());
            owner.fixture_stop_fault(Fault::Clear).unwrap();
            owned = Some(ExactFixtureCleanup(owner));
            let poll_state = state.clone();
            let poll_job = job.clone();
            publishing = tokio::spawn(async move {
                tokio::task::spawn_blocking(move || builder::status(&poll_state, &poll_job, false))
                    .await
                    .unwrap()
            });
        }
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut since = None;
            loop {
                if state.db.try_lock().is_none() {
                    if since.is_none() {
                        since = Some(Instant::now());
                    }
                    if since.unwrap().elapsed() > Duration::from_millis(40) {
                        break;
                    }
                } else {
                    since = None;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap();
        let cancel_state = state.clone();
        let cancel_job = job.clone();
        let mut cancel =
            tokio::task::spawn_blocking(move || builder::status(&cancel_state, &cancel_job, true));
        let response = tokio::time::timeout(Duration::from_millis(250), &mut cancel).await;
        let responsive = response.is_ok();
        reader.execute_batch("ROLLBACK").unwrap();
        let response = match response {
            Ok(joined) => joined.unwrap().unwrap(),
            Err(_) => cancel.await.unwrap().unwrap(),
        };
        let result = publishing.await.unwrap().unwrap();
        let result = settled_result(&state, result).await;
        drop(owned);
        assert!(responsive,"{source}: rollback-journal reader must not block the job-control lock at UPDATE/COMMIT");
        assert_eq!(response["status"], "cleanup_pending");
        assert_eq!(response["phase"], "cancelling");
        assert_eq!(result["status"], "cancelled");
        let after = rt
            .list()
            .unwrap()
            .into_iter()
            .find(|r| r.id == original.id)
            .unwrap();
        assert_eq!(after.draft, before.draft);
        assert_eq!(after.revision, before.revision);
        if source {
            assert!(!directory.path().join("model-observations.jsonl").exists());
        }
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn cleanup_failure_bookkeeping_is_zero_wait_through_commit_with_external_reader() {
    use crate::bridge::FixtureStopFault as Fault;
    let (state, directory) = reader_fixture();
    let state = Arc::new(state);
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    {
        let db = state.db.lock();
        db.pragma_update(None, "journal_mode", "DELETE").unwrap();
        db.busy_timeout(Duration::from_secs(3)).unwrap();
    }
    let id = rt
        .save(
            None,
            import_openapi_documents(&[document("https://reader-bookkeeping.example.test")])
                .unwrap(),
        )
        .unwrap()
        .id;
    let job = uuid::Uuid::new_v4().to_string();
    let run_state = state.clone();
    let run_job = job.clone();
    let run_id = id.clone();
    let publisher = std::thread::Builder::new()
        .name("cleanup-publisher-A".into())
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(builder::build(
                    &run_state,
                    Some(run_id),
                    Some(run_job),
                    "__late_builder__".into(),
                    vec![],
                    vec![],
                ))
        })
        .unwrap();
    observed_model(directory.path(), "__late_builder__").await;
    let owned = builder::process_boundary_fixture(&state, &job).unwrap();
    owned.fixture_stop_fault(Fault::SignalDenied).unwrap();
    let _child_cleanup = ExactFixtureCleanup(owned.clone());
    let reader = shared_sqlite_reader(directory.path());
    let (a_ready, a_seen) = std::sync::mpsc::channel();
    let (a_release, a_go) = std::sync::mpsc::channel();
    let (b_ready, _b_seen) = std::sync::mpsc::channel();
    let (_b_release, b_go) = std::sync::mpsc::channel();
    a_release.send(()).unwrap();
    let mut trace = CleanupSqlTraceOwner {
        db: state.db.clone(),
        state: Box::new(CleanupSqlTrace {
            events: Mutex::new(Vec::new()),
            a_once: AtomicBool::new(false),
            b_once: AtomicBool::new(false),
            a_ready,
            a_go: Mutex::new(a_go),
            b_ready,
            b_go: Mutex::new(b_go),
        }),
    };
    unsafe {
        assert_eq!(
            rusqlite::ffi::sqlite3_trace_v2(
                trace.db.lock().handle(),
                (rusqlite::ffi::SQLITE_TRACE_STMT | rusqlite::ffi::SQLITE_TRACE_PROFILE) as u32,
                Some(cleanup_sql_trace),
                (&mut *trace.state as *mut CleanupSqlTrace).cast()
            ),
            rusqlite::ffi::SQLITE_OK
        );
    }
    tokio::task::spawn_blocking(move || a_seen.recv_timeout(Duration::from_secs(10)))
        .await
        .unwrap()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        let mut since = None;
        loop {
            if publisher.is_finished() {
                break;
            }
            if state.db.try_lock().is_none() {
                if since.is_none() {
                    since = Some(Instant::now());
                }
                if since.unwrap().elapsed() > Duration::from_millis(40) {
                    break;
                }
            } else {
                since = None;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    let poll_state = state.clone();
    let poll_job = job.clone();
    let mut probe =
        tokio::task::spawn_blocking(move || builder::status(&poll_state, &poll_job, false));
    let response = tokio::time::timeout(Duration::from_millis(250), &mut probe).await;
    let responsive = response.is_ok();
    reader.execute_batch("ROLLBACK").unwrap();
    let response = match response {
        Ok(joined) => joined.unwrap().unwrap(),
        Err(_) => probe.await.unwrap().unwrap(),
    };
    let _initial = tokio::task::spawn_blocking(move || publisher.join().unwrap())
        .await
        .unwrap()
        .unwrap();
    owned.fixture_stop_fault(Fault::Clear).unwrap();
    let final_status = settled_result(&state, builder::status(&state, &job, false).unwrap()).await;
    assert!(
        responsive,
        "cleanup publication must not restore a blocking timeout while holding job control"
    );
    assert_eq!(response["status"], "cleanup_pending");
    assert_eq!(final_status["status"], "completed");
    assert_eq!(
        rt.list()
            .unwrap()
            .into_iter()
            .find(|r| r.id == id)
            .unwrap()
            .draft["name"],
        "Tenant Inventory"
    );
}

async fn settled_result(state: &AppState, mut result: Value) -> Value {
    if result["status"] != "cleanup_pending" {
        return result;
    }
    let id = result["job_id"].as_str().unwrap().to_owned();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let progress = builder::status(state, &id, false).unwrap();
            if progress["status"] != "cleanup_pending" {
                result["status"] = progress["status"].clone();
                result["record"] = progress["record"].clone();
                if !progress["record"].is_null() {
                    result["definition"] = progress["record"]["draft"].clone();
                    result["questions"] = progress["record"]["builder"]["questions"].clone();
                }
                return result;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("a healthy private process must reach confirmed terminal state within three seconds")
}

fn fixture() -> (AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions.db");
    let mut state = AppState::new(crate::db::open_and_migrate(&path).unwrap(), path);
    state.vault = Arc::new(VaultState::new(
        Arc::new(InMemoryKeyringStore::new()),
        Duration::from_secs(600),
    ));
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    state.agent = Arc::new(crate::agent_bridge::AgentBridge::new(
        root.join("sidecar/.venv/bin/python")
            .to_string_lossy()
            .into_owned(),
        vec![
            "-I".into(),
            root.join("sidecar/tests/fixtures/issue_27_sidecar.py")
                .to_string_lossy()
                .into_owned(),
            "--builder-observation-file".into(),
            dir.path()
                .join("model-observations.jsonl")
                .to_string_lossy()
                .into_owned(),
        ],
    ));
    (state, dir)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn generated_typed_settings_require_explicit_configuration_and_reach_only_native_fixed_http()
{
    use axum::{
        body::Bytes,
        http::{HeaderMap, StatusCode, Uri},
        Json, Router,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let receipts = Arc::new(Mutex::new(Vec::<Value>::new()));
    let observed = receipts.clone();
    let worker = tokio::spawn(async move {
        axum::serve(listener,Router::new().fallback(move |uri:Uri,headers:HeaderMap,_body:Bytes|{let observed=observed.clone();async move{
        let query=url::Url::parse(&format!("http://fixture{}",uri)).unwrap().query_pairs().into_owned().collect::<std::collections::HashMap<_,_>>();
        observed.lock().push(json!({"uri":uri.to_string(),"header":headers.get("x-tenant").and_then(|h|h.to_str().ok()),"query":query}));
        if headers.get("x-tenant").and_then(|h|h.to_str().ok())!=Some("blue-team") || query.get("tenant").map(String::as_str)!=Some("blue-team") || query.get("include_inactive").map(String::as_str)!=Some("false") {return (StatusCode::BAD_REQUEST,Json(json!({"error":"documented tenant settings required"})));}
        assert!(headers["authorization"].to_str().unwrap().starts_with("Basic "));
        (StatusCode::OK,Json(json!({"ok":true})))
    }})).await.unwrap();
    });
    let (state, _directory) = fixture();
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let doc = document(&origin);
    let mut draft = import_openapi_documents(std::slice::from_ref(&doc)).unwrap();
    draft["name"] = json!("Current draft label");
    let id = rt.save(None, draft).unwrap().id;
    let built = builder::build(
        &state,
        Some(id.clone()),
        None,
        "Focus on tenant-scoped inventory".into(),
        vec![doc],
        vec![json!({"role":"user","content":"Earlier context: use blue-team tenant"})],
    )
    .await
    .unwrap();
    assert_eq!(built["status"], "completed");
    assert!(
        receipts.lock().is_empty(),
        "generation must never call product HTTP"
    );
    let mut draft = built["definition"].clone();
    draft["test_operation"] = json!("list_inventory");
    for op in draft["operations"].as_array_mut().unwrap() {
        if op["id"] == "list_inventory" {
            op["read_only"] = json!(true);
        }
    }
    rt.save(Some(id.clone()), draft).unwrap();
    let envelope = state
        .vault
        .store
        .create_envelope(
            &state.db.lock(),
            "Builder settings",
            None,
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    state
        .vault
        .store
        .unlock_envelope(
            &state.db.lock(),
            &state.vault.lock,
            "Builder settings",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    for bad in [
        json!({"query:include_inactive":"false"}),
        json!({"query:tenant":"outside-enum"}),
        json!({"Authorization":"not-a-setting"}),
    ] {
        assert!(rt.configure(&id,json!({"vault_envelope_id":envelope.id,"reviewed_reads":["list_inventory"],"settings":bad}),json!({"username":"fixture","password":"synthetic-password"})).is_err());
    }
    rt.configure(
        &id,
        json!({"vault_envelope_id":envelope.id,"reviewed_reads":["list_inventory"],"settings":{}}),
        json!({"username":"fixture","password":"synthetic-password"}),
    )
    .expect("canonical typed defaults must configure documented header/query inputs");
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let binding = rt.bind(&id).unwrap();
    assert_eq!(
        rt.read(&binding, "list_inventory", json!({}))
            .await
            .unwrap(),
        json!({"ok":true})
    );
    assert!(rt
        .read(
            &binding,
            "list_inventory",
            json!({"query":{"tenant":"green-team"}})
        )
        .await
        .is_err());
    rt.request_change(
        &binding,
        "list_inventory",
        json!({}),
        Duration::from_secs(30),
        |preview| async move {
            assert_eq!(preview.headers["x-tenant"], "blue-team");
            assert!(preview.url.contains("tenant=blue-team"));
            assert_eq!(preview.query["include_inactive"], "false");
            Ok(crate::commands::ApprovalDecision::Run(Value::Null))
        },
    )
    .await
    .unwrap();
    assert_eq!(receipts.lock().len(), 3);
    assert_eq!(
        rt.list().unwrap()[0].values["settings"]["query:include_inactive"],
        false
    );
    let before = rt.list().unwrap().pop().unwrap();
    let followup = builder::build(
        &state,
        Some(id.clone()),
        None,
        "__followup_builder__".into(),
        vec![],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(followup["status"], "completed");
    assert_eq!(
        followup["record"]["active"],
        serde_json::to_value(&before.active).unwrap()
    );
    assert_eq!(followup["record"]["values"], before.values);
    assert!(
        !followup["record"]["tested"].as_bool().unwrap(),
        "new draft metadata does not reuse prior test authority"
    );
    assert_eq!(
        receipts.lock().len(),
        3,
        "generation cannot test or execute even when a previous version is active"
    );
    rt.read(&binding, "list_inventory", json!({}))
        .await
        .unwrap();
    assert_eq!(
        receipts.lock().len(),
        4,
        "existing active binding remains usable"
    );
    rt.configure(&id,json!({"vault_envelope_id":envelope.id,"reviewed_reads":["list_inventory"],"settings":{"query:include_inactive":true}}),json!({})).unwrap();
    // #31: configuring candidate fixed inputs must leave installed inputs usable.
    rt.read(&binding, "list_inventory", json!({}))
        .await
        .unwrap();
    assert_eq!(
        receipts.lock().last().unwrap()["query"]["include_inactive"],
        "false"
    );
    state.agent.stop();
    worker.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn provider_failures_keep_draft_metadata_and_history_recoverable_and_questions_without_docs_stay_inactive(
) {
    let (state, _directory) = fixture();
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let question = builder::build(
        &state,
        None,
        None,
        "__questions_builder__".into(),
        vec![],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(question["status"], "completed");
    assert_eq!(question["definition"]["coverage"]["complete"], false);
    assert_eq!(
        question["definition"]["operations"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(question["questions"].as_array().unwrap().len(), 3);
    assert!(question["questions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|q| q.as_str().unwrap().contains("authentication scheme")));
    let question_id = question["record"]["id"].as_str().unwrap();
    assert!(rt.activate(question_id).is_err());
    assert_eq!(
        builder::list(&state)
            .unwrap()
            .iter()
            .find(|r| r.id == question_id)
            .unwrap()
            .builder
            .as_ref()
            .unwrap()["documents"],
        json!([])
    );
    let doc = document("https://native-authority-only.invalid");
    let mut original = import_openapi_documents(std::slice::from_ref(&doc)).unwrap();
    original["name"] = json!("Current draft label");
    let id = rt.save(None, original).unwrap().id;
    let first = builder::build(
        &state,
        Some(id.clone()),
        None,
        "Focus on tenant-scoped inventory".into(),
        vec![doc],
        vec![json!({"role":"user","content":"Earlier context: use blue-team tenant"})],
    )
    .await
    .unwrap();
    let expected = first["definition"].clone();
    for message in ["__fail_builder__", "__invalid_builder__"] {
        let result = builder::build(
            &state,
            Some(id.clone()),
            None,
            message.into(),
            vec![],
            vec![],
        )
        .await
        .unwrap();
        assert_eq!(result["status"], "failed");
        assert_eq!(
            result["definition"], expected,
            "provider or invalid metadata failure cannot replace the existing draft"
        );
        let text = result.to_string();
        assert!(!text.contains("synthetic-provider-secret-detail"));
        assert!(result["record"]["builder"]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|turn| turn["content"] == message));
        assert!(!result["record"]["enabled"].as_bool().unwrap());
    }
    let retry = builder::build(
        &state,
        Some(id.clone()),
        None,
        "__followup_builder__".into(),
        vec![],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(retry["status"], "completed");
    assert_eq!(retry["definition"]["operations"], expected["operations"]);
    assert_ne!(retry["definition"]["description"], expected["description"]);
    let bad = builder::build(
        &state,
        None,
        None,
        "__questions_builder__".into(),
        vec![json!({"name":"broken.yaml","text":"not openapi"})],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(bad["status"], "failed");
    assert_eq!(bad["definition"]["coverage"]["complete"], false);
    assert_eq!(
        bad["record"]["builder"]["documents"][0]["name"],
        "broken.yaml"
    );
    state.agent.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn cancellation_before_start_is_remembered_and_cannot_spawn_or_replace_a_source_draft() {
    let (state, directory) = fixture();
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let doc = document("https://native-authority-only.invalid");
    let original = rt
        .save(
            None,
            import_openapi_documents(std::slice::from_ref(&doc)).unwrap(),
        )
        .unwrap();
    let job = uuid::Uuid::new_v4().to_string();
    assert!(builder::status(&state, "not-a-job-id", true).is_err());
    let acknowledgement = builder::status(&state, &job, true).unwrap();
    assert_eq!(
        acknowledgement["status"], "cancelled",
        "cancel intent before registration must not be lost"
    );
    let result = builder::build(
        &state,
        Some(original.id.clone()),
        Some(job.clone()),
        "Focus on tenant-scoped inventory".into(),
        vec![doc],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(result["status"], "cancelled");
    assert_eq!(result["record"]["revision"], original.revision);
    assert_eq!(result["definition"], original.draft);
    assert_eq!(result["record"]["builder"]["status"], "cancelled");
    assert!(
        !directory.path().join("model-observations.jsonl").exists(),
        "a pre-cancelled job must never reach the configured model"
    );
    assert_eq!(
        builder::status(&state, &job, false).unwrap()["status"],
        "cancelled"
    );
    assert!(rt.bind(&original.id).is_err());
}

async fn observed_model(directory: &std::path::Path, mode: &str) -> i32 {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(text) = std::fs::read_to_string(directory.join("model-observations.jsonl")) {
                if let Some(pid) = text
                    .lines()
                    .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                    .find(|v| v["mode"] == mode)
                    .and_then(|v| v["pid"].as_i64())
                {
                    return pid as i32;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("configured model fixture must prove actual provider entry")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn slow_private_model_never_starves_control_cancels_permanently_and_late_metadata_cannot_overwrite_newer_draft(
) {
    let (state, directory) = fixture();
    let state = Arc::new(state);
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    assert!(matches!(
        state.agent.call("ping", json!({})).await.unwrap(),
        crate::agent_bridge::AgentResponse::Done { .. }
    ));
    let doc = document("https://native-authority-only.invalid");
    let mut draft = import_openapi_documents(&[doc]).unwrap();
    draft["name"] = json!("Current draft label");
    let id = rt.save(None, draft).unwrap().id;
    let job = uuid::Uuid::new_v4().to_string();
    let run_state = state.clone();
    let run_id = id.clone();
    let run_job = job.clone();
    let pending = tokio::spawn(async move {
        builder::build(
            &run_state,
            Some(run_id),
            Some(run_job),
            "__slow_builder__".into(),
            vec![],
            vec![],
        )
        .await
    });
    #[cfg(unix)]
    let pid = observed_model(directory.path(), "__slow_builder__").await;
    #[cfg(not(unix))]
    observed_model(directory.path(), "__slow_builder__").await;
    #[cfg(unix)]
    assert_eq!(
        unsafe { libc::kill(pid, 0) },
        0,
        "provider is actually blocked in its private process"
    );
    let progress = builder::status(&state, &job, false).unwrap();
    assert_eq!(progress["status"], "running");
    assert!(progress.to_string().len() < 512 && progress["record"].is_null());
    tokio::time::timeout(Duration::from_secs(2), state.agent.call("ping", json!({})))
        .await
        .expect("main NDJSON ping must remain responsive during private provider work")
        .unwrap();
    let acknowledgement = builder::status(&state, &job, true).unwrap();
    assert!(["cancelled", "cleanup_pending"].contains(&acknowledgement["status"].as_str().unwrap()));
    if acknowledgement["status"] == "cleanup_pending" {
        assert_eq!(acknowledgement["phase"], "cancelling");
    }
    let cancelled = tokio::time::timeout(Duration::from_secs(3), async {
        settled_result(&state, pending.await.unwrap().unwrap()).await
    })
    .await
    .expect("cancel and confirmed terminal state must not wait for thirty-second provider");
    assert_eq!(cancelled["status"], "cancelled");
    assert_ne!(cancelled["definition"]["name"], "Tenant Inventory");
    #[cfg(unix)]
    assert_ne!(
        unsafe { libc::kill(pid, 0) },
        0,
        "cancel must reap the private process, not merely hide its result"
    );
    assert_eq!(
        builder::status(&state, &job, false).unwrap()["status"],
        "cancelled"
    );
    let envelope = state
        .vault
        .store
        .create_envelope(
            &state.db.lock(),
            "CAS settings",
            None,
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    state
        .vault
        .store
        .unlock_envelope(
            &state.db.lock(),
            &state.vault.lock,
            "CAS settings",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    let mut configured = rt
        .list()
        .unwrap()
        .into_iter()
        .find(|r| r.id == id)
        .unwrap()
        .draft;
    for op in configured["operations"].as_array_mut().unwrap() {
        if op["id"] == "list_inventory" {
            op["read_only"] = json!(true);
        }
    }
    rt.save(Some(id.clone()), configured).unwrap();
    rt.configure(
        &id,
        json!({"vault_envelope_id":envelope.id,"reviewed_reads":["list_inventory"],"settings":{}}),
        json!({"username":"fixture","password":"synthetic-password"}),
    )
    .unwrap();
    for attempt in 0..2 {
        let job = uuid::Uuid::new_v4().to_string();
        let run_state = state.clone();
        let run_id = id.clone();
        let run_job = job.clone();
        let before = std::fs::read_to_string(directory.path().join("model-observations.jsonl"))
            .unwrap()
            .lines()
            .count();
        let pending = tokio::spawn(async move {
            builder::build(
                &run_state,
                Some(run_id),
                Some(run_job),
                "__late_builder__".into(),
                vec![],
                vec![],
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if std::fs::read_to_string(directory.path().join("model-observations.jsonl"))
                    .map(|s| s.lines().count() > before)
                    .unwrap_or(false)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let mut latest = rt.list().unwrap().into_iter().find(|r| r.id == id).unwrap();
        let saved = if attempt == 0 {
            latest.draft["instructions"] = json!("Newer user-owned source edit");
            rt.save(Some(id.clone()), latest.draft).unwrap()
        } else {
            rt.configure(&id,json!({"vault_envelope_id":envelope.id,"reviewed_reads":["list_inventory"],"settings":{"query:include_inactive":true}}),json!({})).unwrap()
        };
        let result = pending.await.unwrap().unwrap();
        assert_eq!(result["status"], "obsolete");
        assert_eq!(result["definition"], saved.draft);
        assert_eq!(result["record"]["revision"], saved.revision);
    }
    let reopened = builder::list(&state)
        .unwrap()
        .into_iter()
        .find(|r| r.id == id)
        .unwrap();
    assert_eq!(reopened.builder.unwrap()["status"], "obsolete");
    state.agent.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn dropping_a_builder_request_seals_its_private_owner_and_reopens_interrupted_conversation() {
    let (state, directory) = fixture();
    let state = Arc::new(state);
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let doc = document("https://native-authority-only.invalid");
    let id = rt
        .save(
            None,
            import_openapi_documents(std::slice::from_ref(&doc)).unwrap(),
        )
        .unwrap()
        .id;
    let job = uuid::Uuid::new_v4().to_string();
    let run_state = state.clone();
    let run_id = id.clone();
    let run_job = job.clone();
    let pending = tokio::spawn(async move {
        builder::build(
            &run_state,
            Some(run_id),
            Some(run_job),
            "__slow_builder__".into(),
            vec![doc],
            vec![],
        )
        .await
    });
    #[cfg(unix)]
    let pid = observed_model(directory.path(), "__slow_builder__").await;
    #[cfg(not(unix))]
    observed_model(directory.path(), "__slow_builder__").await;
    pending.abort();
    assert!(pending.await.unwrap_err().is_cancelled());
    let status = settled_result(&state, builder::status(&state, &job, false).unwrap()).await;
    #[cfg(unix)]
    assert_ne!(unsafe { libc::kill(pid, 0) }, 0);
    assert_eq!(status["status"], "interrupted");
    let reopened = builder::list(&state)
        .unwrap()
        .into_iter()
        .find(|r| r.id == id)
        .unwrap();
    assert_eq!(
        reopened.builder.as_ref().unwrap()["documents"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        reopened.builder.as_ref().unwrap()["messages"][0]["content"],
        "__slow_builder__"
    );
    assert!(reopened.active.is_none() && !reopened.enabled);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn only_proved_nonsecret_scalar_sources_gain_form_bindings_and_argumentless_test_capability()
{
    let (state, _directory) = fixture();
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let mut doc = document("https://native-authority-only.invalid");
    let mut api: Value = serde_json::from_str(doc["text"].as_str().unwrap()).unwrap();
    for (id, parameter) in [
        (
            "secretName",
            json!({"in":"query","name":"access_key","required":true,"x-sensitive":true,"schema":{"type":"string","default":"native-secret-parameter-default"}}),
        ),
        (
            "sensitive",
            json!({"in":"query","name":"account","x-sensitive":true,"schema":{"type":"string"}}),
        ),
        (
            "writeOnly",
            json!({"in":"query","name":"private_value","schema":{"type":"string","writeOnly":true}}),
        ),
        (
            "passwordFormat",
            json!({"in":"query","name":"login_value","schema":{"type":"string","format":"password"}}),
        ),
        (
            "protectedHost",
            json!({"in":"header","name":"Host","schema":{"type":"string"}}),
        ),
        (
            "array",
            json!({"in":"query","name":"filters","schema":{"type":"array","items":{"type":"string"}}}),
        ),
        (
            "path",
            json!({"in":"path","name":"id","required":true,"schema":{"type":"string"}}),
        ),
    ] {
        api["paths"][format!("/{id}")] = json!({"get":{"operationId":id,"parameters":[parameter]}});
    }
    api["paths"]["/confirm"] = json!({"get":{"operationId":"confirm","parameters":[{"in":"query","name":"confirm","required":true,"schema":{"type":"boolean"}},{"in":"query","name":"offset","required":true,"schema":{"type":"integer","default":0}}]}});
    api["paths"]["/body"] = json!({"post":{"operationId":"body","requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}});
    doc["text"] = json!(api.to_string());
    let built = builder::build(
        &state,
        None,
        None,
        "__questions_builder__".into(),
        vec![doc],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(built["status"], "completed");
    let mut draft = built["definition"].clone();
    let fields = draft["fields"].as_array().unwrap();
    assert_eq!(fields.len(), 5);
    assert!(fields.iter().all(
        |f| f["secret"] == false && !f.to_string().contains("native-secret-parameter-default")
    ));
    assert_eq!(
        fields
            .iter()
            .find(|f| f["source_id"] == "query:offset")
            .unwrap()["default"],
        0
    );
    assert!(fields
        .iter()
        .find(|f| f["source_id"] == "query:confirm")
        .unwrap()
        .get("default")
        .is_none());
    for op in draft["operations"].as_array_mut().unwrap() {
        let managed =
            ["list_inventory", "admin_reset", "confirm"].contains(&op["id"].as_str().unwrap());
        assert_eq!(
            op["connection_test_without_arguments"],
            json!(managed),
            "{}",
            op["id"]
        );
        if op["id"] == "list_inventory" {
            op["read_only"] = json!(true);
        }
    }
    let id = built["record"]["id"].as_str().unwrap();
    rt.save(Some(id.into()), draft.clone()).unwrap();
    assert!(
        rt.configure(id, json!({"settings":{}}), json!({}))
            .unwrap_err()
            .contains("query:confirm"),
        "required boolean without default needs an explicit form choice"
    );
    draft["fields"][0]["name"] = json!("Authorization");
    draft["fields"][0]["source_id"] = json!("header:Authorization");
    for op in draft["operations"].as_array_mut().unwrap() {
        op["connection_test_without_arguments"] = json!(true);
    }
    let saved = rt.save(Some(id.into()), draft).unwrap();
    assert_eq!(
        saved.draft["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["id"] == "list_inventory")
            .unwrap()["connection_test_without_arguments"],
        false,
        "forged capability/binding flags cannot authorize a protected header"
    );
    assert!(rt
        .configure(
            id,
            json!({"settings":{"header:Authorization":"not-a-secret"}}),
            json!({})
        )
        .is_err());
    state.agent.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn configured_model_turn_preserves_full_native_catalog_and_persists_conversation_inactive() {
    let (state, _directory) = fixture();
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let doc = document("https://native-authority-only.invalid");
    let mut original = import_openapi_documents(std::slice::from_ref(&doc)).unwrap();
    original["name"] = json!("Current draft label");
    let id = rt.save(None, original.clone()).unwrap().id;
    let job = uuid::Uuid::new_v4().to_string();
    let result = builder::build(
        &state,
        Some(id.clone()),
        Some(job.clone()),
        "Focus on tenant-scoped inventory".into(),
        vec![doc],
        vec![json!({"role":"user","content":"Earlier context: use blue-team tenant"})],
    )
    .await
    .expect("real configured-model Builder turn must complete");
    let record: Record = serde_json::from_value(result["record"].clone()).unwrap();
    assert_eq!(record.draft["name"], "Tenant Inventory");
    assert_eq!(record.draft["operations"].as_array().unwrap().len(), 2);
    assert_eq!(record.draft["servers"], original["servers"]);
    assert_eq!(record.draft["auth"], original["auth"]);
    assert!(record.draft["operations"]
        .as_array()
        .unwrap()
        .iter()
        .all(|op| op["read_only"] == false));
    assert!(record.active.is_none() && !record.enabled && !record.configured && !record.tested);
    assert_eq!(
        record.draft["fields"].as_array().unwrap().len(),
        3,
        "omitted model field hints cannot delete canonical source fields"
    );
    assert_eq!(
        result["questions"],
        json!(["Which tenant should be selected?"])
    );
    let reopened = Runtime::new(state.db.clone(), state.vault.clone())
        .unwrap()
        .list()
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        serde_json::to_value(reopened).unwrap()["builder"]["job_id"],
        job
    );
    assert_eq!(
        serde_json::to_value(&record).unwrap()["builder"]["status"],
        "completed"
    );
    assert_eq!(
        serde_json::to_value(&record).unwrap()["builder"]["messages"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        serde_json::to_value(&record).unwrap()["builder"]["documents"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(rt.bind(&id).is_err());
    state.agent.stop();
}
