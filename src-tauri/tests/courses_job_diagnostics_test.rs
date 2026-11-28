#![cfg(unix)]
//! Job failures retain useful fixed validation messages, never arbitrary error text.
use ccie_terminal_lib::{
    courses::{
        runtime::CourseRuntime,
        service::{JobAction, JobState},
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
fn job_failure_reports_allowlisted_validation_without_leaking_arbitrary_errors() {
    for (failure, expected) in [
        ("invalid bounded curriculum fragment", "The model returned a curriculum fragment outside the required lesson-count or synopsis bounds."),
        ("private model text or credential must not escape", "Course stage stopped."),
        ("provider_timeout", "configured inference deadline"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.sqlite");
        let conn = Arc::new(Mutex::new(db::open_and_migrate(&path).unwrap()));
        let runtime = Arc::new(CourseRuntime::open(conn, &path).unwrap());
        let course = runtime.store.create("Diagnostic regression", Intake { baseline: "beginner".into(), goals: "Check safe job diagnostics".into(), study_minutes: 30, mode: CoverageMode::Full, generate_videos: false }).unwrap();
        let job = runtime.store.start_job(&course.id, course.revision, "import", None, JobAction::Reselect).unwrap();
        runtime.spawn_workspace_job(job.clone(), move |_, _| async move {
            if failure == "provider_timeout" {
                Err(anyhow::Error::new(ccie_terminal_lib::courses::worker::WorkerError {
                    code: failure.into(), message: "private model text or credential".into(),
                }))
            } else { Err(anyhow::anyhow!(failure)) }
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let current = runtime.store.job(&course.id, &job.id).unwrap();
            if !current.state.active() {
                assert_eq!(current.state, JobState::Failed);
                let message = current.error.unwrap();
                assert!(message.contains(expected), "unexpected safe diagnostic: {message}");
                assert!(!message.contains("private model text or credential"));
                break;
            }
            assert!(Instant::now() < deadline, "job did not finish");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
