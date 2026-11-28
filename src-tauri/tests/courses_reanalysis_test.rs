use ccie_terminal_lib::courses::{
    service::{JobAction, JobState},
    store::*,
};
use parking_lot::Mutex;
use rusqlite::{params, Connection};
use serde_json::json;
use std::sync::Arc;

type Fixture = (
    tempfile::TempDir,
    Arc<Mutex<Connection>>,
    CourseStore,
    Course,
    Approval,
);
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let conn = Arc::new(Mutex::new(
        ccie_terminal_lib::db::open_and_migrate(&dir.path().join("db")).unwrap(),
    ));
    let store = CourseStore::new(conn.clone());
    let intake = Intake {
        baseline: "new".into(),
        goals: "Learn the retained body".into(),
        study_minutes: 30,
        mode: CoverageMode::Concise,
        generate_videos: false,
    };
    let course = store.create("Unchanged title", intake.clone()).unwrap();
    store
        .attach_source(
            &course.id,
            course.revision,
            SourceDraft {
                title: "Retained source".into(),
                kind: SourceKind::Txt,
                origin: SourceOrigin::Local {
                    display_name: "source.txt".into(),
                },
                sha256: "a".repeat(64),
                bytes: 20,
                extractor_version: "fixture".into(),
                warnings: vec![],
            },
            vec![SourceSection {
                ordinal: 0,
                locator: Locator::Lines { start: 1, end: 1 },
                status: SectionStatus::Ready,
                text: "Retained body facts.".into(),
            }],
        )
        .unwrap();
    store
        .save_plan(&course.id, intake, json!({"lessons": ["saved lesson"]}))
        .unwrap();
    let approval = store
        .approve(
            &course.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 1000,
            },
        )
        .unwrap();
    let course = store.get(&course.id).unwrap();
    (dir, conn, store, course, approval)
}
fn old_records(
    conn: &Arc<Mutex<Connection>>,
    course: &Course,
    approval: &Approval,
) -> (String, String, Vec<String>) {
    let conn = conn.lock();
    let revision = conn
        .query_row(
            "SELECT body FROM course_revisions WHERE course_id=?1 AND revision=?2",
            params![course.id, course.revision],
            |row| row.get(0),
        )
        .unwrap();
    let approval = conn
        .query_row(
            "SELECT body FROM course_approvals WHERE id=?1",
            [&approval.id],
            |row| row.get(0),
        )
        .unwrap();
    let tasks = conn
        .prepare(
            "SELECT body FROM course_tasks WHERE course_id=?1 AND revision=?2 ORDER BY task_key",
        )
        .unwrap()
        .query_map(params![course.id, course.revision], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<String>>>()
        .unwrap();
    (revision, approval, tasks)
}
fn cost_rows(conn: &Arc<Mutex<Connection>>, id: &str) -> Vec<Vec<rusqlite::types::Value>> {
    let conn = conn.lock();
    let mut statement = conn
        .prepare("SELECT * FROM course_costs WHERE course_id=?1 ORDER BY request_id")
        .unwrap();
    let columns = statement.column_count();
    let values = statement
        .query_map([id], |row| {
            (0..columns).map(|column| row.get(column)).collect()
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    values
}
#[test]
fn same_scope_rebuild_preserves_paid_history_and_requires_new_authorization() {
    let (_dir, conn, store, course, approval) = fixture();
    store
        .begin_task(&course.id, &approval.id, "saved", TaskKind::Text)
        .unwrap();
    store
        .reserve_cost(
            &course.id,
            &approval.id,
            "saved",
            1,
            "paid_request",
            Some(100),
        )
        .unwrap();
    store
        .mark_cost_submitted(&course.id, "paid_request")
        .unwrap();
    store
        .settle_cost(
            &course.id,
            "paid_request",
            Some(50),
            Usage {
                input_tokens: Some(10),
                output_tokens: Some(5),
                provider_request_id: None,
            },
        )
        .unwrap();
    store
        .complete(
            &course.id,
            &approval.id,
            "saved",
            1,
            json!({"saved": "immutable"}),
        )
        .unwrap();
    let before = old_records(&conn, &course, &approval);
    let inventory = store
        .revision_inventory(&course.id, course.revision)
        .unwrap();
    let costs = cost_rows(&conn, &course.id);
    let next = store
        .prepare_reanalysis(&course.id, course.revision, &course.fingerprint)
        .unwrap();
    assert_eq!(next.revision, course.revision + 1);
    assert_eq!(next.title, course.title);
    assert_eq!(next.intake, course.intake);
    assert!(
        next.plan.is_none() && next.active_approval_id.is_none() && next.fingerprint.is_empty()
    );
    assert_eq!(
        store.revision_inventory(&course.id, next.revision).unwrap(),
        inventory
    );
    assert_eq!(old_records(&conn, &course, &approval), before);
    assert_eq!(cost_rows(&conn, &course.id), costs);
    assert!(store
        .begin_task(&course.id, &approval.id, "new", TaskKind::Text)
        .is_err());
    assert!(store
        .prepare_reanalysis(&course.id, course.revision, &course.fingerprint)
        .is_err());
    assert!(store
        .prepare_reanalysis(&course.id, next.revision, &next.fingerprint)
        .is_err());
    assert_eq!(store.get(&course.id).unwrap().revision, next.revision);
    let conn = conn.lock();
    for table in ["course_tasks", "course_analysis_grants", "course_approvals"] {
        let count: i64 = conn
            .query_row(
                &format!("SELECT count(*) FROM {table} WHERE course_id=?1 AND revision=?2"),
                params![course.id, next.revision],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0, "rebuild must not copy or authorize {table}");
    }
}
#[test]
fn stale_or_active_rebuild_is_atomic_and_leaves_approval_intact() {
    let (_dir, conn, store, course, approval) = fixture();
    let before = old_records(&conn, &course, &approval);
    assert!(store
        .prepare_reanalysis(&course.id, course.revision - 1, &course.fingerprint)
        .is_err());
    assert!(store
        .prepare_reanalysis(&course.id, course.revision, &"f".repeat(64))
        .is_err());
    let job = store
        .start_job(
            &course.id,
            course.revision,
            "export",
            Some(approval.id.clone()),
            JobAction::Reselect,
        )
        .unwrap();
    assert!(store
        .prepare_reanalysis(&course.id, course.revision, &course.fingerprint)
        .is_err());
    assert_eq!(old_records(&conn, &course, &approval), before);
    assert_eq!(
        store.get(&course.id).unwrap().active_approval_id,
        Some(approval.id)
    );
    store
        .finish_job(&course.id, &job.id, JobState::Completed, None, None, None)
        .unwrap();
    assert!(store
        .prepare_reanalysis(&course.id, course.revision, &course.fingerprint)
        .is_ok());
}
#[test]
fn held_submitted_and_unknown_charges_block_rebuild_without_rewriting_history() {
    for phase in 0..3 {
        let (_dir, conn, store, course, approval) = fixture();
        store
            .begin_task(&course.id, &approval.id, "pending", TaskKind::Text)
            .unwrap();
        store
            .reserve_cost(
                &course.id,
                &approval.id,
                "pending",
                1,
                "pending_request",
                Some(100),
            )
            .unwrap();
        if phase > 0 {
            store
                .mark_cost_submitted(&course.id, "pending_request")
                .unwrap();
        }
        if phase > 1 {
            store
                .settle_cost(
                    &course.id,
                    "pending_request",
                    None,
                    Usage {
                        input_tokens: None,
                        output_tokens: None,
                        provider_request_id: None,
                    },
                )
                .unwrap();
        }
        let before = old_records(&conn, &course, &approval);
        assert!(store
            .prepare_reanalysis(&course.id, course.revision, &course.fingerprint)
            .is_err());
        assert_eq!(old_records(&conn, &course, &approval), before);
        let current = store.get(&course.id).unwrap();
        assert_eq!(current.revision, course.revision);
        assert_eq!(current.active_approval_id, Some(approval.id));
    }
}
