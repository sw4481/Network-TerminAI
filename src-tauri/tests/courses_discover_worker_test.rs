#![cfg(unix)]
use ccie_terminal_lib::courses::worker::{ExtractionRequest, ProbeCancellation, WorkerSupervisor};
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::PathBuf,
    time::Duration,
};

struct Files(PathBuf);
impl Files {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "course-discover-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(
            path.join("input"),
            b"<head><base href='../'></head><a href='child'>read</a>",
        )
        .unwrap();
        std::fs::write(path.join("output"), b"").unwrap();
        Self(path)
    }
    fn request(&self) -> ExtractionRequest {
        ExtractionRequest {
            input_path: self.0.join("input"),
            output_path: self.0.join("output"),
            kind: "html".into(),
            sha256: format!(
                "{:x}",
                Sha256::digest(std::fs::read(self.0.join("input")).unwrap())
            ),
        }
    }
}
impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn fake(body: &str) -> WorkerSupervisor {
    WorkerSupervisor::trusted_script(
        PathBuf::from("/usr/bin/python3"),
        format!("import sys,json,time\nr=json.loads(sys.stdin.readline())\n{body}"),
    )
    .unwrap()
}
const OK: &str = "print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],type='completed',result=dict(links=0,truncated=False,base_href=None))))";

#[tokio::test]
async fn actual_discovery_uses_inherited_descriptors_and_preserves_owned_output() {
    let files = Files::new();
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/src");
    let script = format!("import sys,runpy;sys.path.insert(0,{});runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')", serde_json::to_string(&source).unwrap());
    // Use the worktree venv interpreter; import the trusted worktree explicitly.
    let supervisor = WorkerSupervisor::trusted_script(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("sidecar/.venv/bin/python"),
        script,
    )
    .unwrap();
    let output = std::fs::File::open(files.0.join("output")).unwrap();
    let inode = output.metadata().unwrap().ino();
    let report = supervisor
        .discover_links(
            "job",
            "links",
            1,
            files.request(),
            Duration::from_secs(3),
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        (report.links, report.truncated, report.base_href.as_deref()),
        (1, false, Some("../"))
    );
    assert_eq!(
        std::fs::metadata(files.0.join("output")).unwrap().ino(),
        inode
    );
    assert_eq!(
        std::fs::read_to_string(files.0.join("output")).unwrap(),
        "{\"href\":\"child\"}\n"
    );
    std::fs::write(files.0.join("output"), b"").unwrap();
    std::fs::write(files.0.join("input"), b"\xff").unwrap();
    assert_eq!(
        supervisor
            .discover_links(
                "job",
                "links",
                2,
                files.request(),
                Duration::from_secs(3),
                ProbeCancellation::new()
            )
            .await
            .unwrap_err()
            .code,
        "extract_text"
    );
    assert_eq!(std::fs::metadata(files.0.join("output")).unwrap().len(), 0);
}

#[tokio::test]
async fn discovery_response_schema_counts_identity_and_transport_are_strict() {
    let files = Files::new();
    let report = fake(OK)
        .discover_links(
            "job",
            "links",
            1,
            files.request(),
            Duration::from_secs(3),
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(report.links, 0);
    for body in [
        OK.replace("links=0", "links=513"), OK.replace("links=0", "links=True"),
        OK.replace("truncated=False", "truncated=0"),
        OK.replace("base_href=None", "base_href='é'*1025"),
        OK.replace(",base_href=None", ""),
        OK.replace("base_href=None", "base_href=None,extra=True"),
        OK.replace("r['job_id']", "'stale'"), OK.replace("r['attempt']", "2"),
        "print('x'*65536)".into(), "print('{}\\n{}')".into(),
        "print('{\"protocol\":1,\"protocol\":1}')".into(),
        "print(json.dumps(dict(protocol=1,job_id='job',task_id='links',attempt=1,type='completed',result=dict(sections=1,text_bytes=1,no_text=0,units=1))))".into(),
    ] {
        assert!(fake(&body).discover_links("job", "links", 1, files.request(), Duration::from_secs(3),
            ProbeCancellation::new()).await.is_err(), "{body}");
    }
}

#[tokio::test]
async fn discovery_input_cap_kind_cancellation_and_deadline_are_bounded() {
    let files = Files::new();
    let mut request = files.request();
    request.kind = "pdf".into();
    assert_eq!(
        fake(OK)
            .discover_links(
                "job",
                "links",
                1,
                request,
                Duration::from_secs(3),
                ProbeCancellation::new()
            )
            .await
            .unwrap_err()
            .code,
        "worker_request"
    );
    let request = files.request();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&request.input_path)
        .unwrap()
        .set_len(8 * 1024 * 1024 + 1)
        .unwrap();
    assert_eq!(
        fake(OK)
            .discover_links(
                "job",
                "links",
                1,
                request,
                Duration::from_secs(3),
                ProbeCancellation::new()
            )
            .await
            .unwrap_err()
            .code,
        "extract_limit"
    );
    std::fs::write(files.0.join("input"), b"<p>x</p>").unwrap();
    let slow = fake("time.sleep(60)");
    assert_eq!(
        slow.discover_links(
            "job",
            "links",
            1,
            files.request(),
            Duration::from_millis(50),
            ProbeCancellation::new()
        )
        .await
        .unwrap_err()
        .code,
        "worker_timeout"
    );
    let cancel = ProbeCancellation::new();
    cancel.cancel();
    assert_eq!(
        slow.discover_links(
            "job",
            "links",
            1,
            files.request(),
            Duration::from_secs(3),
            cancel
        )
        .await
        .unwrap_err()
        .code,
        "worker_cancelled"
    );
}
