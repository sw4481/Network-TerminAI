use ccie_terminal_lib::{
    courses::{
        runtime::CourseRuntime,
        service::{JobAction, JobState},
        store::{CoverageMode, Intake},
    },
    db,
};
use parking_lot::Mutex;
use std::sync::Arc;

#[test]
fn job_ownership_revision_exclusion_and_restart_are_durable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let conn = Arc::new(Mutex::new(db::open_and_migrate(&path).unwrap()));
    let runtime = CourseRuntime::open(conn.clone(), &path).unwrap();
    let intake = Intake {
        baseline: String::new(),
        goals: "Learn source material".into(),
        study_minutes: 30,
        mode: CoverageMode::Concise,
        generate_videos: false,
    };
    let a = runtime.store.create("A", intake.clone()).unwrap();
    let b = runtime.store.create("B", intake).unwrap();
    let job = runtime
        .store
        .start_job(&a.id, a.revision, "import", None, JobAction::Reselect)
        .unwrap();
    assert!(runtime.store.job(&b.id, &job.id).is_err());
    assert!(runtime
        .store
        .start_job(&b.id, b.revision, "import", None, JobAction::Reselect)
        .is_err());
    drop(runtime);
    let runtime = CourseRuntime::open(conn, &path).unwrap();
    let interrupted = runtime.store.job(&a.id, &job.id).unwrap();
    assert_eq!(interrupted.state, JobState::Interrupted);
    assert!(interrupted.sequence > job.sequence);
    assert!(runtime
        .store
        .start_job(&a.id, a.revision + 1, "import", None, JobAction::Reselect)
        .is_err());
    let next = runtime
        .store
        .start_job(&a.id, a.revision, "import", None, JobAction::Reselect)
        .unwrap();
    runtime
        .store
        .finish_job(&a.id, &next.id, JobState::Completed, None, None, None)
        .unwrap();
    assert!(runtime
        .store
        .finish_job(&a.id, &next.id, JobState::Failed, None, None, None)
        .is_err());
}

#[tokio::test]
async fn cancellation_only_addresses_the_owning_course_and_releases_the_worker_slot() {
    use ccie_terminal_lib::courses::{service::JobResult, worker::WorkerSupervisor};
    use std::{path::PathBuf, time::Duration};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let conn = Arc::new(Mutex::new(db::open_and_migrate(&path).unwrap()));
    let rt = Arc::new(CourseRuntime::open(conn, &path).unwrap());
    let intake = Intake {
        baseline: String::new(),
        goals: "study".into(),
        study_minutes: 10,
        mode: CoverageMode::Concise,
        generate_videos: false,
    };
    let a = rt.store.create("A", intake.clone()).unwrap();
    let b = rt.store.create("B", intake).unwrap();
    let job = rt
        .store
        .start_job(&a.id, a.revision, "import", None, JobAction::Reselect)
        .unwrap();
    let id = a.id.clone();
    rt.spawn_workspace_job(job.clone(), move |_, cancel| async move {
        let worker = WorkerSupervisor::trusted_script(
            PathBuf::from("/usr/bin/python3"),
            "import time;time.sleep(60)".into(),
        )
        .unwrap();
        worker
            .probe(&id, "owned_probe", 1, Duration::from_secs(30), cancel)
            .await
            .map_err(|_| anyhow::anyhow!("probe stopped"))?;
        Ok((JobResult::default(), None))
    });
    assert!(rt.cancel_workspace(&b.id, &job.id).is_err());
    assert_eq!(
        rt.store.job(&a.id, &job.id).unwrap().state,
        JobState::Running
    );
    assert_eq!(
        rt.cancel_workspace(&a.id, &job.id).unwrap().state,
        JobState::Cancelling
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if !rt.store.job(&a.id, &job.id).unwrap().state.active() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        rt.store.job(&a.id, &job.id).unwrap().state,
        JobState::Cancelled
    );
    assert!(rt.store.ensure_workspace_idle().is_ok());
    let job = rt
        .store
        .start_job(&a.id, a.revision, "import", None, JobAction::Reselect)
        .unwrap();
    rt.spawn_workspace_job(job.clone(), move |_, cancel| async move {
        while !cancel.is_cancelled() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        anyhow::bail!("shutdown cancelled pending work")
    });
    let closing = rt.clone();
    assert!(
        tokio::task::spawn_blocking(move || closing.shutdown_workspace())
            .await
            .unwrap()
    );
    assert_eq!(
        rt.store.job(&a.id, &job.id).unwrap().state,
        JobState::Cancelled
    );
    let job = rt
        .store
        .start_job(&a.id, a.revision, "import", None, JobAction::Reselect)
        .unwrap();
    rt.spawn_workspace_job(job.clone(), move |_, _| async move {
        panic!("shutdown must reject subsequent dispatch")
    });
    assert_eq!(
        rt.store.job(&a.id, &job.id).unwrap().state,
        JobState::Cancelled
    );
}
