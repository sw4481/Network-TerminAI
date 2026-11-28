#![cfg(unix)]
use ccie_terminal_lib::courses::worker::{ProbeCancellation, WorkerSupervisor};
use std::{path::PathBuf, time::Duration};

fn python() -> PathBuf {
    PathBuf::from("/usr/bin/python3")
}
fn worker(body: &str) -> WorkerSupervisor {
    WorkerSupervisor::trusted_script(
        python(),
        format!("import sys,json,time,os\nr=json.loads(sys.stdin.readline())\n{body}"),
    )
    .unwrap()
}
const OK: &str = "print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],type='completed',result=dict(worker='courses',operations=['probe']))))";

#[tokio::test]
async fn actual_python_course_module_health() {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/src");
    let script = format!("import sys,runpy;sys.path.insert(0,{});sys.argv=['ccie_sidecar.courses.worker'];runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')", serde_json::to_string(&source).unwrap());
    let supervisor = WorkerSupervisor::trusted_script(python(), script).unwrap();
    assert_eq!(
        supervisor
            .probe(
                "real_job",
                "real_task",
                1,
                Duration::from_secs(3),
                ProbeCancellation::new()
            )
            .await
            .unwrap()
            .operations,
        ["probe"]
    );
}

#[tokio::test]
async fn subprocess_health_and_strict_failures() {
    let good = worker(OK);
    assert_eq!(
        good.probe(
            "job",
            "task",
            1,
            Duration::from_secs(3),
            ProbeCancellation::new()
        )
        .await
        .unwrap()
        .worker,
        "courses"
    );
    for body in [
        "print('not json')",
        "print('x'*65536)",
        "print('{}',end='')",
        "sys.exit(2)",
        "print('['*200+'0'+']'*200)",
        "print('{}\\n{}')",
        "print(json.dumps(dict(protocol=1,job_id='job',task_id='task',attempt=True,type='completed',result=dict(worker='courses',operations=['probe']))))",
        "print(json.dumps(dict(protocol=1,job_id='job',task_id='task',attempt=1,type='completed',result=dict(worker='courses',operations=['generate']))))",
        "print(json.dumps(dict(protocol=1,job_id='job',task_id='task',attempt=1,type='completed',extra=True,result=dict(worker='courses',operations=['probe']))))",
        "r['job_id']='wrong';\n",
    ] {
        let script = if body.contains("wrong") {
            format!("{body}{OK}")
        } else {
            body.to_owned()
        };
        assert!(
            worker(&script)
                .probe(
                    "job",
                    "task",
                    1,
                    Duration::from_secs(3),
                    ProbeCancellation::new()
                )
                .await
                .is_err(),
            "{body}"
        );
    }
}

#[tokio::test]
async fn normal_exit_cleans_descendant_and_preserves_failure_status() {
    let directory = std::env::temp_dir().join(format!(
        "courses-normal-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&directory).unwrap();
    let marker = directory.join("survived");
    let script = format!("pid=os.fork()\nif pid==0:\n os.close(1)\n os.close(2)\n time.sleep(0.8)\n open({},'w').write('orphan')\n os._exit(0)\n{OK}", serde_json::to_string(&marker).unwrap());
    worker(&script)
        .probe(
            "job",
            "task",
            1,
            Duration::from_secs(3),
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!marker.exists(), "descendant survived normal leader exit");
    let failed = worker(&format!("{OK}\nsys.exit(7)"));
    assert_eq!(
        failed
            .probe(
                "job",
                "task",
                1,
                Duration::from_secs(3),
                ProbeCancellation::new()
            )
            .await
            .unwrap_err()
            .code,
        "worker_exit"
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn future_drop_reaps_parent_and_stops_descendant() {
    let directory = std::env::temp_dir().join(format!(
        "courses-worker-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&directory).unwrap();
    let ids = directory.join("ids");
    let marker = directory.join("survived");
    let ids_json = serde_json::to_string(&ids).unwrap();
    let marker_json = serde_json::to_string(&marker).unwrap();
    let supervisor = worker(&format!("pid=os.fork()\nif pid==0:\n time.sleep(0.8)\n open({marker_json},'w').write('orphan')\n os._exit(0)\nopen({ids_json},'w').write(str(os.getpid())+' '+str(pid))\ntime.sleep(60)"));
    let mut probe = Box::pin(supervisor.probe(
        "job",
        "task",
        1,
        Duration::from_secs(5),
        ProbeCancellation::new(),
    ));
    tokio::select! {
        result = &mut probe => panic!("probe exited early: {result:?}"),
        _ = async {
            tokio::time::timeout(Duration::from_secs(3), async {
                while std::fs::read_to_string(&ids).map(|s| s.split_whitespace().count() != 2).unwrap_or(true) { tokio::time::sleep(Duration::from_millis(10)).await; }
            }).await.unwrap();
        } => {}
    }
    assert_eq!(
        supervisor
            .probe(
                "job2",
                "task",
                1,
                Duration::from_secs(1),
                ProbeCancellation::new()
            )
            .await
            .unwrap_err()
            .code,
        "worker_busy"
    );
    let parent: i32 = std::fs::read_to_string(&ids)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    drop(probe);
    assert_eq!(
        unsafe { libc::waitpid(parent, std::ptr::null_mut(), libc::WNOHANG) },
        -1
    );
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ECHILD)
    );
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert!(!marker.exists(), "descendant survived future cancellation");
    assert_eq!(
        supervisor
            .probe(
                "again",
                "task",
                1,
                Duration::from_millis(100),
                ProbeCancellation::new()
            )
            .await
            .unwrap_err()
            .code,
        "worker_timeout"
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn timeout_cancel_and_invalid_identity_are_bounded() {
    let slow = worker("time.sleep(60)");
    let error = slow
        .probe(
            "job",
            "task",
            1,
            Duration::from_millis(100),
            ProbeCancellation::new(),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "worker_timeout");
    let cancel = ProbeCancellation::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        trigger.cancel();
    });
    assert_eq!(
        slow.probe("job", "task", 1, Duration::from_secs(3), cancel)
            .await
            .unwrap_err()
            .code,
        "worker_cancelled"
    );
    assert!(slow
        .probe(
            "../bad",
            "task",
            1,
            Duration::from_secs(3),
            ProbeCancellation::new()
        )
        .await
        .is_err());
    assert!(slow
        .probe(
            "job",
            "task",
            0,
            Duration::from_secs(3),
            ProbeCancellation::new()
        )
        .await
        .is_err());
}
