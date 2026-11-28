use ccie_terminal_lib::courses::store::*;
use parking_lot::Mutex;
use std::sync::Arc;
fn fixture() -> (CourseStore, String, Arc<Mutex<rusqlite::Connection>>) {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    for sql in [
        include_str!("../migrations/V0102__courses.sql"),
        include_str!("../migrations/V0103__course_execution.sql"),
        include_str!("../migrations/V0104__course_sources.sql"),
        include_str!("../migrations/V0105__course_crawls.sql"),
        include_str!("../migrations/V0106__course_analysis_progress.sql"),
        include_str!("../migrations/V0107__course_workspace_jobs.sql"),
        include_str!("../migrations/V0108__course_cost_reconciliation.sql"),
    ] {
        conn.execute_batch(sql).unwrap();
    }
    let conn = Arc::new(Mutex::new(conn));
    let s = CourseStore::new(conn.clone());
    let i = Intake {
        baseline: "new".into(),
        goals: "learn".into(),
        study_minutes: 1,
        mode: CoverageMode::Full,
        generate_videos: false,
    };
    let c = s.create("Costs", i.clone()).unwrap();
    s.save_plan(&c.id, i, serde_json::json!({})).unwrap();
    let a = s
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 100,
            },
        )
        .unwrap();
    s.begin_task(&c.id, &a.id, "lesson", TaskKind::Text)
        .unwrap();
    s.reserve_cost(&c.id, &a.id, "lesson", 1, "request", Some(20))
        .unwrap();
    s.mark_cost_submitted(&c.id, "request").unwrap();
    s.settle_cost(
        &c.id,
        "request",
        None,
        Usage {
            provider_request_id: Some("provider-exact".into()),
            ..Usage::default()
        },
    )
    .unwrap();
    (s, c.id, conn)
}
fn verified() -> Usage {
    Usage {
        input_tokens: Some(12),
        output_tokens: Some(3),
        provider_request_id: Some("provider-exact".into()),
    }
}
#[test]
fn explicit_verified_truth_is_audited_once_and_not_a_retry_waiver() {
    let (s, id, conn) = fixture();
    let rev = s.get(&id).unwrap().revision;
    let entry = s.costs_get(&id, rev).unwrap().remove(0);
    assert!(s
        .reconcile_cost(
            &id,
            rev,
            entry.clone(),
            10,
            verified(),
            false,
            "invoice line 42"
        )
        .is_err());
    assert!(s
        .reconcile_cost(&id, rev, entry.clone(), 10, verified(), true, "")
        .is_err());
    assert_eq!(s.cost_summary(&id).unwrap().unknown_count, 1);
    let settled = s
        .reconcile_cost(
            &id,
            rev,
            entry.clone(),
            30,
            verified(),
            true,
            "Verified provider invoice line 42; usage dashboard 12/3",
        )
        .unwrap();
    assert_eq!(settled.state, CostState::Known);
    assert_eq!(settled.actual_micros, Some(30));
    assert!(s.cost_summary(&id).unwrap().overrun);
    let audit:(String,String,i32,String,i64,i64)=conn.lock().query_row("SELECT request_id,task_key,attempt,provider_request_id,actual_micros,acknowledged FROM course_cost_reconciliations",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).unwrap();
    assert_eq!(
        audit,
        (
            "request".into(),
            "lesson".into(),
            1,
            "provider-exact".into(),
            30,
            1
        )
    );
    assert!(s
        .reconcile_cost(&id, rev, entry, 0, verified(), true, "retry is not proof")
        .is_err());
    assert!(
        s.reserve_cost(
            &id,
            &settled.approval_id,
            "lesson",
            1,
            "new_request",
            Some(1)
        )
        .is_err(),
        "reconciliation does not acknowledge an overrun"
    );
    assert!(conn
        .lock()
        .execute("DELETE FROM course_cost_reconciliations", [])
        .is_err());
}
#[test]
fn stale_foreign_or_changed_identity_rejected_and_audit_failure_rolls_back_settlement() {
    let (s, id, conn) = fixture();
    let rev = s.get(&id).unwrap().revision;
    let entry = s.costs_get(&id, rev).unwrap().remove(0);
    assert!(s.costs_get(&id, rev + 1).is_err());
    assert!(s
        .reconcile_cost(&id, rev + 1, entry.clone(), 10, verified(), true, "invoice")
        .is_err());
    for field in [
        "course_id",
        "approval_id",
        "task_key",
        "currency",
        "request_id",
    ] {
        let mut changed = serde_json::to_value(&entry).unwrap();
        changed[field] = "foreign".into();
        assert!(s
            .reconcile_cost(
                &id,
                rev,
                serde_json::from_value(changed).unwrap(),
                10,
                verified(),
                true,
                "invoice"
            )
            .is_err());
    }
    let mut changed = entry.clone();
    changed.attempt += 1;
    assert!(s
        .reconcile_cost(&id, rev, changed, 10, verified(), true, "invoice")
        .is_err());
    let mut wrong = verified();
    wrong.provider_request_id = Some("other-provider-request".into());
    assert!(s
        .reconcile_cost(&id, rev, entry.clone(), 10, wrong, true, "invoice")
        .is_err());
    conn.lock().execute_batch("CREATE TRIGGER audit_failure BEFORE INSERT ON course_cost_reconciliations BEGIN SELECT RAISE(ABORT,'fixture disk failure'); END;").unwrap();
    assert!(s
        .reconcile_cost(&id, rev, entry.clone(), 10, verified(), true, "invoice")
        .is_err());
    assert_eq!(s.cost_summary(&id).unwrap().unknown_count, 1);
    assert_eq!(s.costs_get(&id, rev).unwrap()[0], entry);
}
#[test]
fn verified_zero_requires_proof_and_usage_identity_is_not_erased() {
    let (s, id, _) = fixture();
    let rev = s.get(&id).unwrap().revision;
    let entry = s.costs_get(&id, rev).unwrap().remove(0);
    assert!(s
        .reconcile_cost(
            &id,
            rev,
            entry.clone(),
            0,
            Usage::default(),
            true,
            "invoice"
        )
        .is_err());
    let zero = s
        .reconcile_cost(
            &id,
            rev,
            entry,
            0,
            verified(),
            true,
            "Provider confirms cancelled request billed zero; verified invoice",
        )
        .unwrap();
    assert_eq!(zero.actual_micros, Some(0));
    assert_eq!(s.cost_summary(&id).unwrap().unknown_count, 0);
}
#[test]
fn historical_analysis_liability_remains_owned_by_exact_grant_and_attempt() {
    let (s, id, conn) = fixture();
    let c = s.get(&id).unwrap();
    conn.lock()
        .execute(
            "INSERT INTO course_analysis_grants VALUES('analysis_grant',?1,?2,'{}')",
            rusqlite::params![id, c.revision],
        )
        .unwrap();
    conn.lock().execute("INSERT INTO course_analysis_costs SELECT 'analysis_request',course_id,revision,'analysis_grant','summary_0',2,currency,max_micros,actual_micros,state,usage,settled_revision FROM course_costs WHERE course_id=?1",[&id]).unwrap();
    let newer = s
        .save_plan(&id, c.intake, serde_json::json!({"changed":true}))
        .unwrap();
    let entry = s
        .costs_get(&id, newer.revision)
        .unwrap()
        .into_iter()
        .find(|e| e.request_id == "analysis_request")
        .unwrap();
    assert_eq!(entry.revision, c.revision);
    s.reconcile_cost(
        &id,
        newer.revision,
        entry,
        8,
        verified(),
        true,
        "Verified historical analysis usage dashboard",
    )
    .unwrap();
    let identity:(String,String,i32,i64,i64)=conn.lock().query_row("SELECT approval_id,task_key,attempt,cost_revision,revision FROM course_cost_reconciliations",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).unwrap();
    assert_eq!(
        identity,
        (
            "analysis_grant".into(),
            "summary_0".into(),
            2,
            c.revision,
            newer.revision
        )
    );
    assert_eq!(
        s.cost_summary(&id).unwrap().unknown_count,
        1,
        "unrelated unknown production request remains blocking"
    );
}
#[test]
fn active_job_or_unsafe_snapshot_cannot_be_reconciled() {
    let (s, id, conn) = fixture();
    let rev = s.get(&id).unwrap().revision;
    let entry = s.costs_get(&id, rev).unwrap().remove(0);
    let job = s
        .start_job(
            &id,
            rev,
            "generation",
            Some(entry.approval_id.clone()),
            ccie_terminal_lib::courses::service::JobAction::Generation {
                approval_id: entry.approval_id.clone(),
            },
        )
        .unwrap();
    assert!(s
        .reconcile_cost(
            &id,
            rev,
            entry.clone(),
            1,
            verified(),
            true,
            "verified invoice"
        )
        .is_err());
    s.finish_job(
        &id,
        &job.id,
        ccie_terminal_lib::courses::service::JobState::Failed,
        None,
        None,
        None,
    )
    .unwrap();
    conn.lock()
        .execute(
            "UPDATE course_costs SET max_micros=9007199254740992 WHERE request_id='request'",
            [],
        )
        .unwrap();
    assert!(s.costs_get(&id, rev).is_err());
    let mut unsafe_entry = entry;
    unsafe_entry.max_micros = 9_007_199_254_740_992;
    assert!(s
        .reconcile_cost(
            &id,
            rev,
            unsafe_entry,
            1,
            verified(),
            true,
            "verified invoice"
        )
        .is_err());
    assert_eq!(s.cost_summary(&id).unwrap().unknown_count, 1);
}
#[test]
fn operator_rejects_unsafe_integer_money_and_usage_without_clearing_unknown() {
    for (actual, tokens) in [(9_007_199_254_740_992, 1), (1, 9_007_199_254_740_992)] {
        let (s, id, _) = fixture();
        let rev = s.get(&id).unwrap().revision;
        let entry = s.costs_get(&id, rev).unwrap().remove(0);
        assert!(s
            .reconcile_cost(
                &id,
                rev,
                entry,
                actual,
                Usage {
                    input_tokens: Some(tokens),
                    ..verified()
                },
                true,
                "verified invoice"
            )
            .is_err());
        assert_eq!(s.cost_summary(&id).unwrap().unknown_count, 1);
    }
}
