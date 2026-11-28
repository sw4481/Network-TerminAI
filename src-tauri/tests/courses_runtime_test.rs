use ccie_terminal_lib::courses::{
    runtime::CourseRuntime,
    store::{Budget, CoverageMode, Intake, TaskKind, TaskStatus},
};
use parking_lot::Mutex;
use std::{path::Path, sync::Arc};

fn open(path: &Path) -> anyhow::Result<CourseRuntime> {
    let conn = ccie_terminal_lib::db::open_and_migrate(path)?;
    CourseRuntime::open(Arc::new(Mutex::new(conn)), path)
}

#[test]
fn live_owner_blocks_recovery_until_its_lock_is_released() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("courses.db");
    let a = open(&path).unwrap();
    let intake = Intake {
        baseline: String::new(),
        goals: "BGP".into(),
        study_minutes: 60,
        mode: CoverageMode::Concise,
        generate_videos: false,
    };
    let course = a.store.create("BGP", intake.clone()).unwrap();
    a.store
        .save_plan(&course.id, intake, serde_json::json!({}))
        .unwrap();
    let approval = a
        .store
        .approve(
            &course.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 0,
            },
        )
        .unwrap();
    for key in ["live", "done"] {
        a.store
            .begin_task(&course.id, &approval.id, key, TaskKind::Text)
            .unwrap();
    }
    a.store
        .complete(
            &course.id,
            &approval.id,
            "done",
            1,
            serde_json::json!({"asset":"done.md"}),
        )
        .unwrap();
    a.store
        .checkpoint(
            &course.id,
            &approval.id,
            "live",
            1,
            serde_json::json!({"stage":"saved"}),
        )
        .unwrap();
    let error = match open(&path) {
        Ok(_) => panic!("second owner acquired live database"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("unavailable"));
    assert_eq!(
        a.store.get_task(&course.id, "live").unwrap().status,
        TaskStatus::Running
    );
    // Distinct full database filenames must not collide merely because stems match.
    let other = open(&dir.path().join("courses.sqlite")).unwrap();
    drop(other);
    drop(a);
    assert!(dir.path().join("courses.db.courses.lock").exists());
    let b = open(&path).unwrap();
    let interrupted = b.store.get_task(&course.id, "live").unwrap();
    assert_eq!(interrupted.status, TaskStatus::Interrupted);
    assert_eq!(
        interrupted.checkpoint,
        Some(serde_json::json!({"stage":"saved"}))
    );
    assert_eq!(interrupted.checkpoint_attempt, Some(1));
    assert_eq!(
        b.store.get_task(&course.id, "done").unwrap().status,
        TaskStatus::Completed
    );
    assert!(dir.path().join("courses.db.courses.lock").exists());
}

#[cfg(unix)]
#[test]
fn database_symlink_alias_cannot_acquire_a_second_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("courses.db");
    let alias = dir.path().join("alias.db");
    let owner = open(&path).unwrap();
    std::os::unix::fs::symlink(&path, &alias).unwrap();
    assert!(
        open(&alias).is_err(),
        "symlink alias acquired a second owner"
    );
    assert!(!dir.path().join("alias.db.courses.lock").exists());
    drop(owner);
    assert!(open(&alias).is_ok());
}
