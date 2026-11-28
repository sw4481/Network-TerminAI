#![cfg(unix)]
use ccie_terminal_lib::courses::{
    jobs::{CourseJobs, ProbeMode},
    runtime::CourseRuntime,
    store::{Budget, CompletedAssets, CoverageMode, Intake, TaskAsset, TaskKind, TaskStatus},
    worker::{ProbeCancellation, WorkerSupervisor},
};
use parking_lot::Mutex;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
fn open(path: &Path) -> Arc<CourseRuntime> {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='courses')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    if !exists {
        conn.execute_batch(include_str!("../migrations/V0102__courses.sql"))
            .unwrap();
        conn.execute_batch(include_str!("../migrations/V0103__course_execution.sql"))
            .unwrap();
        for sql in [
            include_str!("../migrations/V0104__course_sources.sql"),
            include_str!("../migrations/V0105__course_crawls.sql"),
            include_str!("../migrations/V0106__course_analysis_progress.sql"),
            include_str!("../migrations/V0107__course_workspace_jobs.sql"),
        ] {
            conn.execute_batch(sql).unwrap();
        }
    }
    Arc::new(CourseRuntime::open(Arc::new(Mutex::new(conn)), path).unwrap())
}
fn approved(r: &CourseRuntime) -> (String, String) {
    let intake = Intake {
        baseline: String::new(),
        goals: "BGP".into(),
        study_minutes: 30,
        mode: CoverageMode::Concise,
        generate_videos: false,
    };
    let c = r.store.create("Probe", intake.clone()).unwrap();
    r.store
        .save_plan(&c.id, intake, serde_json::json!({}))
        .unwrap();
    let a = r
        .store
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 0,
            },
        )
        .unwrap();
    (c.id, a.id)
}
fn script(body: &str) -> WorkerSupervisor {
    WorkerSupervisor::trusted_script(PathBuf::from("/usr/bin/python3"), body.into()).unwrap()
}
fn real() -> WorkerSupervisor {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/src");
    script(&format!("import sys,runpy;sys.path.insert(0,{});runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')",serde_json::to_string(&source).unwrap()))
}
const LIMIT: Duration = Duration::from_secs(3);
#[tokio::test]
async fn actual_probe_persists_reopens_caches_and_reconciles_missing_corrupt_assets() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("jobs.db");
    let runtime = open(&path);
    let (id, a) = approved(&runtime);
    let jobs = CourseJobs::new(runtime.clone(), real());
    let t = jobs
        .probe(
            &id,
            &a,
            "health",
            ProbeMode::Start,
            LIMIT,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(t.status, TaskStatus::Completed);
    let assets = runtime.store.get_task_assets(&id, "health").unwrap();
    assert_eq!(assets.len(), 1);
    jobs.probe(
        &id,
        &a,
        "empty",
        ProbeMode::Start,
        LIMIT,
        ProbeCancellation::new(),
    )
    .await
    .unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute("DELETE FROM course_task_assets WHERE task_key='empty'", [])
        .unwrap();
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM course_costs", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    drop(conn);
    drop(jobs);
    drop(runtime);
    let runtime = open(&path);
    assert_eq!(
        runtime.store.get_task(&id, "empty").unwrap().status,
        TaskStatus::Interrupted
    );
    let jobs = CourseJobs::new(
        runtime.clone(),
        script("raise RuntimeError('must not dispatch cached task')"),
    );
    assert_eq!(
        jobs.probe(
            &id,
            &a,
            "health",
            ProbeMode::Start,
            LIMIT,
            ProbeCancellation::new()
        )
        .await
        .unwrap()
        .attempt,
        1
    );
    let previous_approval = a;
    let a = runtime
        .store
        .approve(
            &id,
            Budget {
                currency: "USD".into(),
                limit_micros: 1,
            },
        )
        .unwrap()
        .id;
    assert!(jobs
        .probe(
            &id,
            &previous_approval,
            "health",
            ProbeMode::Start,
            LIMIT,
            ProbeCancellation::new()
        )
        .await
        .is_err());
    assert_eq!(
        jobs.probe(
            &id,
            &a,
            "health",
            ProbeMode::Start,
            LIMIT,
            ProbeCancellation::new()
        )
        .await
        .unwrap()
        .attempt,
        1
    );
    let mut assets_dir = path.canonicalize().unwrap().into_os_string();
    assets_dir.push(".courses-assets");
    let assets_dir = PathBuf::from(assets_dir);
    let file = assets_dir.join(&assets[0].sha256);
    let original = std::fs::read(&file).unwrap();
    std::fs::write(&file, vec![b'x'; original.len()]).unwrap();
    assert!(jobs
        .probe(
            &id,
            &a,
            "health",
            ProbeMode::Start,
            LIMIT,
            ProbeCancellation::new()
        )
        .await
        .is_err());
    assert_eq!(
        runtime.store.get_task(&id, "health").unwrap().status,
        TaskStatus::Interrupted
    );
    std::fs::write(&file, original).unwrap();
    drop(jobs);
    let jobs = CourseJobs::new(runtime.clone(), real());
    let t = jobs
        .probe(
            &id,
            &a,
            "health",
            ProbeMode::Resume,
            LIMIT,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(t.attempt, 2);
    let assets = runtime.store.get_task_assets(&id, "health").unwrap();
    std::fs::remove_file(assets_dir.join(&assets[0].sha256)).unwrap();
    drop(jobs);
    drop(runtime);
    let runtime = open(&path);
    assert_eq!(
        runtime.store.get_task(&id, "health").unwrap().status,
        TaskStatus::Interrupted
    );
}
#[tokio::test]
async fn approvals_fail_cancel_retry_drop_and_shared_runtime_slot() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = open(&dir.path().join("jobs.db"));
    let (id, a) = approved(&runtime);
    let failed = CourseJobs::new(
        runtime.clone(),
        script("import sys;sys.stdin.readline();sys.exit(9)"),
    );
    assert!(failed
        .probe(
            &id,
            "wrong",
            "health",
            ProbeMode::Start,
            LIMIT,
            ProbeCancellation::new()
        )
        .await
        .is_err());
    assert!(runtime.store.get_task(&id, "health").is_err());
    let draft = runtime
        .store
        .create("Unapproved", runtime.store.get(&id).unwrap().intake)
        .unwrap();
    assert!(failed
        .probe(
            &draft.id,
            &a,
            "health",
            ProbeMode::Start,
            LIMIT,
            ProbeCancellation::new()
        )
        .await
        .is_err());
    assert!(runtime.store.get_task(&draft.id, "health").is_err());
    assert!(failed
        .probe(
            &id,
            &a,
            "health",
            ProbeMode::Start,
            LIMIT,
            ProbeCancellation::new()
        )
        .await
        .is_err());
    assert_eq!(
        runtime.store.get_task(&id, "health").unwrap().status,
        TaskStatus::Failed
    );
    let good = CourseJobs::new(runtime.clone(), real());
    assert_eq!(
        good.probe(
            &id,
            &a,
            "health",
            ProbeMode::Retry,
            LIMIT,
            ProbeCancellation::new()
        )
        .await
        .unwrap()
        .attempt,
        2
    );
    let cancel = ProbeCancellation::new();
    cancel.cancel();
    assert!(good
        .probe(&id, &a, "cancel", ProbeMode::Start, LIMIT, cancel)
        .await
        .is_err());
    assert_eq!(
        runtime.store.get_task(&id, "cancel").unwrap().status,
        TaskStatus::Interrupted
    );
    assert_eq!(
        good.probe(
            &id,
            &a,
            "cancel",
            ProbeMode::Resume,
            LIMIT,
            ProbeCancellation::new()
        )
        .await
        .unwrap()
        .attempt,
        2
    );
    let slow = CourseJobs::new(
        runtime.clone(),
        script("import sys,time;sys.stdin.readline();time.sleep(60)"),
    );
    let mut future = Box::pin(slow.probe(
        &id,
        &a,
        "drop",
        ProbeMode::Start,
        LIMIT,
        ProbeCancellation::new(),
    ));
    tokio::select! {r=&mut future=>panic!("early exit {r:?}"),_=tokio::time::sleep(Duration::from_millis(100))=>{}}
    assert_eq!(
        runtime.store.get_task(&id, "drop").unwrap().status,
        TaskStatus::Running
    );
    assert!(good
        .probe(
            &id,
            &a,
            "other",
            ProbeMode::Start,
            LIMIT,
            ProbeCancellation::new()
        )
        .await
        .is_err());
    assert!(runtime.store.get_task(&id, "other").is_err());
    runtime
        .store
        .checkpoint(&id, &a, "drop", 1, serde_json::json!({"stage":"observed"}))
        .unwrap();
    drop(future);
    assert_eq!(
        runtime.store.get_task(&id, "drop").unwrap().checkpoint,
        Some(serde_json::json!({"stage":"observed"}))
    );
    assert_eq!(
        runtime.store.get_task(&id, "drop").unwrap().status,
        TaskStatus::Interrupted
    );
    assert_eq!(
        good.probe(
            &id,
            &a,
            "drop",
            ProbeMode::Resume,
            LIMIT,
            ProbeCancellation::new()
        )
        .await
        .unwrap()
        .attempt,
        2
    );
}
#[test]
fn manifests_are_atomic_idempotent_attempt_owned_and_copy_with_budget() {
    let dir = tempfile::tempdir().unwrap();
    let r = open(&dir.path().join("jobs.db"));
    let (id, a) = approved(&r);
    r.store
        .begin_task(&id, &a, "health", TaskKind::Text)
        .unwrap();
    let asset = TaskAsset {
        name: "receipt".into(),
        sha256: "a".repeat(64),
        bytes: 1,
    };
    assert!(r
        .store
        .complete_with_assets(&id, &a, "health", 1, &[asset.clone(), asset.clone()])
        .is_err());
    assert!(r.store.get_task_assets(&id, "health").unwrap().is_empty());
    assert_eq!(
        r.store.get_task(&id, "health").unwrap().status,
        TaskStatus::Running
    );
    let conn = rusqlite::Connection::open(dir.path().join("jobs.db")).unwrap();
    conn.execute_batch("CREATE TRIGGER reject_asset BEFORE INSERT ON course_task_assets WHEN NEW.asset_key='reject' BEGIN SELECT RAISE(ABORT,'test rollback'); END;").unwrap();
    let reject = TaskAsset {
        name: "reject".into(),
        ..asset.clone()
    };
    assert!(r
        .store
        .complete_with_assets(&id, &a, "health", 1, &[asset.clone(), reject])
        .is_err());
    assert!(r.store.get_task_assets(&id, "health").unwrap().is_empty());
    assert_eq!(
        r.store.get_task(&id, "health").unwrap().status,
        TaskStatus::Running
    );
    conn.execute_batch("DROP TRIGGER reject_asset").unwrap();
    drop(conn);
    let done = r
        .store
        .complete_with_assets(&id, &a, "health", 1, std::slice::from_ref(&asset))
        .unwrap();
    r.store
        .complete_with_assets(&id, &a, "health", 1, std::slice::from_ref(&asset))
        .unwrap();
    let mut bad = asset.clone();
    bad.bytes = 2;
    assert!(r
        .store
        .complete_with_assets(&id, &a, "health", 1, &[bad])
        .is_err());
    assert!(r
        .store
        .complete_with_assets(&id, &a, "health", 2, std::slice::from_ref(&asset))
        .is_err());
    let snapshot = CompletedAssets {
        task: done,
        assets: vec![asset.clone()],
    };
    assert!(r.store.invalidate_task_assets(&snapshot).unwrap());
    r.store.resume(&id, "health", &a).unwrap();
    assert!(!r.store.invalidate_task_assets(&snapshot).unwrap());
    assert!(r
        .store
        .complete_with_assets(&id, &a, "health", 1, std::slice::from_ref(&asset))
        .is_err());
    r.store
        .complete_with_assets(&id, &a, "health", 2, std::slice::from_ref(&asset))
        .unwrap();
    r.store
        .approve(
            &id,
            Budget {
                currency: "USD".into(),
                limit_micros: 1,
            },
        )
        .unwrap();
    assert_eq!(r.store.get_task_assets(&id, "health").unwrap(), vec![asset]);
}

#[tokio::test]
async fn resume_after_corruption_publishes_new_receipt_without_replacing_old_content() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("jobs.db");
    let runtime = open(&path);
    let (id, approval) = approved(&runtime);
    let jobs = CourseJobs::new(runtime.clone(), real());
    let first = jobs
        .probe(
            &id,
            &approval,
            "health",
            ProbeMode::Start,
            LIMIT,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    let old = runtime
        .store
        .get_task_assets(&id, "health")
        .unwrap()
        .remove(0);
    let mut assets_path = path.canonicalize().unwrap().into_os_string();
    assets_path.push(".courses-assets");
    let assets_path = PathBuf::from(assets_path);
    let old_path = assets_path.join(&old.sha256);
    let corrupt = vec![b'x'; old.bytes as usize];
    std::fs::write(&old_path, &corrupt).unwrap();
    assert!(jobs
        .probe(
            &id,
            &approval,
            "health",
            ProbeMode::Start,
            LIMIT,
            ProbeCancellation::new()
        )
        .await
        .is_err());
    assert_eq!(
        runtime.store.get_task(&id, "health").unwrap().status,
        TaskStatus::Interrupted
    );
    let resumed = jobs
        .probe(
            &id,
            &approval,
            "health",
            ProbeMode::Resume,
            LIMIT,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    let new = runtime
        .store
        .get_task_assets(&id, "health")
        .unwrap()
        .remove(0);
    assert_eq!(resumed.status, TaskStatus::Completed);
    assert_eq!(resumed.attempt, first.attempt + 1);
    assert_ne!(new.sha256, old.sha256);
    runtime
        .assets
        .verify(&ccie_terminal_lib::courses::artifacts::Artifact {
            sha256: new.sha256,
            bytes: new.bytes,
        })
        .unwrap();
    assert_eq!(std::fs::read(old_path).unwrap(), corrupt);
}
