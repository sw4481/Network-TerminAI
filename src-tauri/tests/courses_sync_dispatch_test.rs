#![cfg(unix)]
//! Native synchronous IPC dispatch must not require an entered Tokio runtime.
use ccie_terminal_lib::{
    courses::{
        runtime::CourseRuntime,
        service::{JobAction, JobResult, JobState},
        store::{CoverageMode, Intake},
    },
    db,
};
use parking_lot::Mutex;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[test]
fn synchronous_dispatch_runs_timer_and_persists_completion_without_entered_runtime() {
    assert!(tokio::runtime::Handle::try_current().is_err());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture.sqlite");
    let conn = Arc::new(Mutex::new(db::open_and_migrate(&path).unwrap()));
    let runtime = Arc::new(CourseRuntime::open(conn, &path).unwrap());
    let course = runtime
        .store
        .create(
            "Synchronous dispatch regression",
            Intake {
                baseline: "beginner".into(),
                goals: "Exercise isolated native job dispatch".into(),
                study_minutes: 30,
                mode: CoverageMode::Full,
                generate_videos: false,
            },
        )
        .unwrap();
    let job = runtime
        .store
        .start_job(
            &course.id,
            course.revision,
            "import",
            None,
            JobAction::Reselect,
        )
        .unwrap();
    runtime.spawn_workspace_job(job.clone(), |_, _| async {
        tokio::time::sleep(Duration::from_millis(10)).await;
        Ok((JobResult::default(), None))
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let current = runtime.store.job(&course.id, &job.id).unwrap();
        if current.state == JobState::Completed {
            break;
        }
        assert!(
            current.state.active(),
            "job stopped before completion: {current:?}"
        );
        assert!(
            Instant::now() < deadline,
            "synchronous dispatch did not complete"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(tokio::runtime::Handle::try_current().is_err());
}
