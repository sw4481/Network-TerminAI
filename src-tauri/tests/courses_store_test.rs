use ccie_terminal_lib::courses::store::{
    Budget, CourseStore, CoverageMode, Intake, TaskKind, TaskStatus,
};
use parking_lot::Mutex;
use serde_json::json;
use std::sync::Arc;

fn intake() -> Intake {
    Intake {
        baseline: "routing".into(),
        goals: "BGP".into(),
        study_minutes: 60,
        mode: CoverageMode::Concise,
        generate_videos: false,
    }
}
fn open(path: &std::path::Path) -> CourseStore {
    let conn = ccie_terminal_lib::db::open_and_migrate(path).unwrap();
    CourseStore::new(Arc::new(Mutex::new(conn)))
}
#[test]
fn draft_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("courses.db");
    let store = open(&path);
    let course = store.create("BGP study", intake()).unwrap();
    drop(store);
    let store = open(&path);
    assert_eq!(store.get(&course.id).unwrap().intake, intake());
    assert_eq!(store.list().unwrap().len(), 1);
    assert!(store.get("missing").is_err());
}

#[test]
fn approval_freezes_intake_and_edits_require_new_authorization() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("courses.db"));
    let c = store.create("BGP", intake()).unwrap();
    let budget = Budget {
        currency: "USD".into(),
        limit_micros: 5_000_000,
    };
    assert!(store.approve(&c.id, budget.clone()).is_err());
    assert!(store.save_plan(&c.id, intake(), json!([])).is_err());
    store
        .save_plan(&c.id, intake(), json!({"lessons":["peering"]}))
        .unwrap();
    let a = store.approve(&c.id, budget.clone()).unwrap();
    assert!(!a.intake.generate_videos);
    assert!(store
        .begin_task(&c.id, &a.id, "video", TaskKind::Media)
        .is_err());
    let mut changed = intake();
    changed.generate_videos = true;
    let revised = store.save_plan(&c.id, changed, a.plan.clone()).unwrap();
    assert!(revised.active_approval_id.is_none());
    assert_ne!(revised.fingerprint, a.fingerprint);
    assert!(!store.approval(&a.id).unwrap().intake.generate_videos);
    assert!(store
        .begin_task(&c.id, &a.id, "text", TaskKind::Text)
        .is_err());
    let b = store.approve(&c.id, budget).unwrap();
    assert!(b.intake.generate_videos);
    assert!(store
        .begin_task(&c.id, &b.id, "video", TaskKind::Media)
        .is_ok());
}

#[test]
fn recovery_rejects_stale_results_and_preserves_completed_siblings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("courses.db");
    let store = open(&path);
    let c = store.create("BGP", intake()).unwrap();
    store
        .save_plan(&c.id, intake(), json!({"lessons": ["a", "b"]}))
        .unwrap();
    let a = store
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 0,
            },
        )
        .unwrap();
    assert!(store
        .begin_task(&c.id, "wrong", "a", TaskKind::Text)
        .is_err());
    for key in ["a", "b"] {
        store.begin_task(&c.id, &a.id, key, TaskKind::Text).unwrap();
    }
    store
        .complete(&c.id, &a.id, "a", 1, json!({"asset": "a.md"}))
        .unwrap();
    store
        .complete(&c.id, &a.id, "a", 1, json!({"asset": "a.md"}))
        .unwrap();
    assert!(store
        .complete(&c.id, &a.id, "a", 1, json!({"asset": "changed.md"}))
        .is_err());
    store
        .checkpoint(&c.id, &a.id, "b", 1, json!({"stage": "render"}))
        .unwrap();
    store
        .interrupt(&c.id, &a.id, "b", 1, json!({"reason": "shutdown"}))
        .unwrap();
    drop(store);
    let store = open(&path);
    let resumed = store.resume(&c.id, "b", &a.id).unwrap();
    assert_eq!(resumed.attempt, 2);
    assert_eq!(resumed.checkpoint, Some(json!({"stage": "render"})));
    assert!(store.complete(&c.id, &a.id, "b", 1, json!({})).is_err());
    assert!(store.complete(&c.id, "wrong", "b", 2, json!({})).is_err());
    store
        .fail(&c.id, &a.id, "b", 2, json!({"reason": "temporary"}))
        .unwrap();
    let retry = store.retry(&c.id, "b", &a.id).unwrap();
    assert_eq!(retry.attempt, 3);
    store
        .complete(&c.id, &a.id, "b", 3, json!({"asset": "b.md"}))
        .unwrap();
    assert_eq!(
        store.get_task(&c.id, "a").unwrap().result,
        Some(json!({"asset": "a.md"}))
    );
    assert_eq!(
        store.get_task(&c.id, "b").unwrap().status,
        TaskStatus::Completed
    );
    assert!(store.retry(&c.id, "a", &a.id).is_err());
    assert!(store.get_task("missing", "b").is_err());
    store
        .save_plan(&c.id, intake(), json!({"lessons": ["new"]}))
        .unwrap();
    assert!(store.get_task(&c.id, "a").is_err());
    let b = store.approve(&c.id, a.budget).unwrap();
    store.begin_task(&c.id, &b.id, "a", TaskKind::Text).unwrap();
    assert!(store
        .complete(&c.id, &a.id, "a", 1, json!({"asset":"old.md"}))
        .is_err());
}

#[test]
fn bounded_task_payloads_leave_room_for_checkpoint_and_terminal_result() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("courses.db"));
    let c = store.create("BGP", intake()).unwrap();
    store.save_plan(&c.id, intake(), json!({})).unwrap();
    let a = store
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 0,
            },
        )
        .unwrap();
    store
        .begin_task(&c.id, &a.id, "bounded_task-1", TaskKind::Text)
        .unwrap();
    let checkpoint = json!("c".repeat(64 * 1024 - 2));
    store
        .checkpoint(&c.id, &a.id, "bounded_task-1", 1, checkpoint.clone())
        .unwrap();
    let oversized = json!("x".repeat(64 * 1024 - 1));
    assert!(store
        .checkpoint(&c.id, &a.id, "bounded_task-1", 1, oversized.clone())
        .is_err());
    assert!(store
        .complete(&c.id, &a.id, "bounded_task-1", 1, oversized)
        .is_err());
    let unchanged = store.get_task(&c.id, "bounded_task-1").unwrap();
    assert_eq!(unchanged.status, TaskStatus::Running);
    assert_eq!(unchanged.checkpoint, Some(checkpoint.clone()));
    assert!(unchanged.result.is_none());
    let result = json!("r".repeat(64 * 1024 - 2));
    let completed = store
        .complete(&c.id, &a.id, "bounded_task-1", 1, result.clone())
        .unwrap();
    assert_eq!(completed.status, TaskStatus::Completed);
    assert_eq!(completed.checkpoint, Some(checkpoint));
    assert_eq!(completed.result, Some(result));
}

#[test]
fn task_keys_match_wire_identity_contract() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("courses.db"));
    let c = store.create("BGP", intake()).unwrap();
    store.save_plan(&c.id, intake(), json!({})).unwrap();
    let a = store
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 0,
            },
        )
        .unwrap();
    for key in ["", "has space", "../escape", "é", "line\nfeed"] {
        assert!(
            store.begin_task(&c.id, &a.id, key, TaskKind::Text).is_err(),
            "accepted {key:?}"
        );
    }
    assert!(store
        .begin_task(&c.id, &a.id, &"a".repeat(129), TaskKind::Text)
        .is_err());
    assert!(store
        .begin_task(&c.id, &a.id, &"A".repeat(128), TaskKind::Text)
        .is_ok());
}

#[test]
fn budget_amendment_preserves_completed_work_but_not_old_running_ownership() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("courses.db"));
    let c = store.create("BGP", intake()).unwrap();
    store.save_plan(&c.id, intake(), json!({})).unwrap();
    let a = store
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 1,
            },
        )
        .unwrap();
    store
        .begin_task(&c.id, &a.id, "done", TaskKind::Text)
        .unwrap();
    store
        .complete(&c.id, &a.id, "done", 1, json!({"asset":"done.md"}))
        .unwrap();
    store
        .begin_task(&c.id, &a.id, "pending", TaskKind::Text)
        .unwrap();
    let b = store
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 2,
            },
        )
        .unwrap();
    assert_eq!(b.fingerprint, a.fingerprint);
    assert!(b.revision > a.revision);
    assert_eq!(store.approval(&a.id).unwrap().budget.limit_micros, 1);
    let done = store.get_task(&c.id, "done").unwrap();
    assert_eq!(done.approval_id, b.id);
    assert_eq!(done.result, Some(json!({"asset":"done.md"})));
    assert_eq!(done.status, TaskStatus::Completed);
    store
        .begin_task(&c.id, &b.id, "pending", TaskKind::Text)
        .unwrap();
    assert!(store
        .complete(&c.id, &a.id, "pending", 1, json!({}))
        .is_err());
    assert_eq!(
        store.get_task(&c.id, "pending").unwrap().status,
        TaskStatus::Running
    );
    assert_eq!(store.approve(&c.id, b.budget.clone()).unwrap().id, b.id);
}

#[test]
fn startup_recovery_is_single_claim_and_tracks_checkpoint_origin() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("courses.db");
    let store = open(&path);
    let c = store.create("BGP", intake()).unwrap();
    store.save_plan(&c.id, intake(), json!({})).unwrap();
    let a = store
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 0,
            },
        )
        .unwrap();
    store
        .begin_task(&c.id, &a.id, "work", TaskKind::Text)
        .unwrap();
    assert!(store
        .begin_task(&c.id, &a.id, "work", TaskKind::Text)
        .is_err());
    store
        .checkpoint(&c.id, &a.id, "work", 1, json!({"stage":"saved"}))
        .unwrap();
    drop(store);
    let store = open(&path);
    assert_eq!(store.interrupt_orphan_tasks().unwrap(), 1);
    assert_eq!(store.interrupt_orphan_tasks().unwrap(), 0);
    let resumed = store.resume(&c.id, "work", &a.id).unwrap();
    assert_eq!(resumed.attempt, 2);
    assert_eq!(resumed.checkpoint_attempt, Some(1));
    assert_eq!(resumed.checkpoint, Some(json!({"stage":"saved"})));
    assert!(store.complete(&c.id, &a.id, "work", 1, json!({})).is_err());
    store
        .checkpoint(&c.id, &a.id, "work", 2, json!({"stage":"new"}))
        .unwrap();
    assert_eq!(
        store.get_task(&c.id, "work").unwrap().checkpoint_attempt,
        Some(2)
    );
    store.fail(&c.id, &a.id, "work", 2, json!({})).unwrap();
    let retried = store.retry(&c.id, "work", &a.id).unwrap();
    assert_eq!(retried.attempt, 3);
    assert!(retried.checkpoint.is_none());
    assert!(retried.checkpoint_attempt.is_none());
}
