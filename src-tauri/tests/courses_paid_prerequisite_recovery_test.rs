#![cfg(unix)]
use ccie_terminal_lib::courses::{
    engine::{lesson_task_key, support_task_key},
    service::{JobAction, JobState},
    store::*,
};
use parking_lot::Mutex;
use std::sync::Arc;

fn fixture() -> (CourseStore, Course, Approval, String, String, String) {
    fixture_with_checkpoint(serde_json::json!({"receipt":{"sha256":"a".repeat(64),"bytes":123}}))
}
fn fixture_with_checkpoint(
    checkpoint: serde_json::Value,
) -> (CourseStore, Course, Approval, String, String, String) {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    for sql in [
        include_str!("../migrations/V0102__courses.sql"),
        include_str!("../migrations/V0103__course_execution.sql"),
        include_str!("../migrations/V0104__course_sources.sql"),
        include_str!("../migrations/V0105__course_crawls.sql"),
        include_str!("../migrations/V0106__course_analysis_progress.sql"),
        include_str!("../migrations/V0107__course_workspace_jobs.sql"),
    ] {
        conn.execute_batch(sql).unwrap();
    }
    let s = CourseStore::new(Arc::new(Mutex::new(conn)));
    let i = Intake {
        baseline: "new".into(),
        goals: "learn".into(),
        study_minutes: 30,
        mode: CoverageMode::Full,
        generate_videos: false,
    };
    let c = s.create("Recovery", i.clone()).unwrap();
    let c = s
        .save_plan(&c.id, i, serde_json::json!({"lessons":[{"id":"one"}]}))
        .unwrap();
    let a = s
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 100,
            },
        )
        .unwrap();
    let c = s.get(&c.id).unwrap();
    let j = s
        .start_job(
            &c.id,
            c.revision,
            "generation",
            Some(a.id.clone()),
            JobAction::Generation {
                approval_id: a.id.clone(),
            },
        )
        .unwrap();
    let lesson = lesson_task_key("one");
    let support = support_task_key("one");
    s.begin_task(&c.id, &a.id, &lesson, TaskKind::Text).unwrap();
    s.begin_task(&c.id, &a.id, &support, TaskKind::Text)
        .unwrap();
    use sha2::{Digest, Sha256};
    let request = format!(
        "{:x}",
        Sha256::digest(format!("{}:{}:1", a.id, lesson).as_bytes())
    );
    s.reserve_cost(&c.id, &a.id, &lesson, 1, &request, Some(20))
        .unwrap();
    s.mark_cost_submitted(&c.id, &request).unwrap();
    s.settle_cost(&c.id, &request, Some(10), Usage::default())
        .unwrap();
    s.checkpoint(&c.id, &a.id, &lesson, 1, checkpoint).unwrap();
    s.interrupt(&c.id, &a.id, &lesson, 1, serde_json::json!({}))
        .unwrap();
    s.fail(
        &c.id,
        &a.id,
        &support,
        1,
        serde_json::json!({"reason":"unsupported"}),
    )
    .unwrap();
    s.finish_job(
        &c.id,
        &j.id,
        JobState::Failed,
        Some("support failed".into()),
        None,
        None,
    )
    .unwrap();
    (s, c, a, j.id, lesson, support)
}
#[test]
fn retry_support_replays_paid_lesson_without_new_attempt_or_charge() {
    let (s, c, _a, job, lesson, support) = fixture();
    assert!(s
        .restart_production_job(&c.id, c.revision, &job, None)
        .is_err());
    assert!(s
        .restart_production_job(&c.id, c.revision, &job, Some(&lesson))
        .is_err());
    assert_eq!(s.get_task(&c.id, &lesson).unwrap().attempt, 1);
    s.restart_production_job(&c.id, c.revision, &job, Some(&support))
        .unwrap();
    let prerequisite = s.get_task(&c.id, &lesson).unwrap();
    assert_eq!(prerequisite.status, TaskStatus::Running);
    assert_eq!(
        prerequisite.attempt, 1,
        "receipt replay must not create a dispatch attempt"
    );
    assert_eq!(prerequisite.checkpoint_attempt, Some(1));
    let retried = s.get_task(&c.id, &support).unwrap();
    assert_eq!(retried.attempt, 2);
    assert!(retried.checkpoint.is_none());
    assert_eq!(s.cost_summary(&c.id).unwrap().known_micros, 10);
}
#[test]
fn rejected_support_allows_targeted_lesson_repair_without_losing_feedback() {
    let (s, c, a, job, lesson, support) = fixture();
    s.retry(&c.id, &support, &a.id).unwrap();
    let report = serde_json::json!({"sha256":"b".repeat(64),"bytes":123});
    s.fail(
        &c.id,
        &a.id,
        &support,
        2,
        serde_json::json!({"support_report":report,"reason":"unsupported content"}),
    )
    .unwrap();
    s.restart_production_job(&c.id, c.revision, &job, Some(&lesson))
        .unwrap();
    let repaired = s.get_task(&c.id, &lesson).unwrap();
    assert_eq!(repaired.attempt, 2);
    assert_eq!(repaired.status, TaskStatus::Running);
    assert_eq!(
        repaired.checkpoint.as_ref().unwrap()["repair_support_report"],
        report
    );
    assert_eq!(repaired.checkpoint_attempt, Some(2));
    let dependent = s.get_task(&c.id, &support).unwrap();
    assert_eq!(dependent.attempt, 3);
    assert_eq!(dependent.status, TaskStatus::Running);
    assert!(dependent.checkpoint.is_none());
    assert_eq!(s.cost_summary(&c.id).unwrap().known_micros, 10);
}

#[test]
fn unknown_liability_blocks_even_explicit_support_retry() {
    let (s, c, a, job, _lesson, support) = fixture();
    s.retry(&c.id, &support, &a.id).unwrap();
    s.reserve_cost(&c.id, &a.id, &support, 2, "ambiguous", Some(10))
        .unwrap();
    s.mark_cost_submitted(&c.id, "ambiguous").unwrap();
    s.settle_cost(&c.id, "ambiguous", None, Usage::default())
        .unwrap();
    s.fail(&c.id, &a.id, &support, 2, serde_json::json!({}))
        .unwrap();
    assert!(s
        .restart_production_job(&c.id, c.revision, &job, Some(&support))
        .is_err());
    assert_eq!(s.get_task(&c.id, &support).unwrap().attempt, 2);
    assert_eq!(s.cost_summary(&c.id).unwrap().unknown_count, 1);
}
#[test]
fn malformed_receipt_cannot_unlock_support_retry() {
    for invalid in [
        serde_json::json!({"receipt":{"sha256":"bad","bytes":123}}),
        serde_json::json!({"receipt":null}),
        serde_json::json!({}),
    ] {
        let (s, c, _a, job, _lesson, support) = fixture_with_checkpoint(invalid);
        assert!(s
            .restart_production_job(&c.id, c.revision, &job, Some(&support))
            .is_err());
        assert_eq!(s.get_task(&c.id, &support).unwrap().attempt, 1);
    }
}
