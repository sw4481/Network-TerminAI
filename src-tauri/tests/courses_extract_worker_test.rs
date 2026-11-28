#![cfg(unix)]
use ccie_terminal_lib::courses::worker::{ExtractionRequest, ProbeCancellation, WorkerSupervisor};
use std::{
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::PathBuf,
    time::Duration,
};

struct Files(PathBuf);
impl Files {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "course-extract-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(dir.join("input"), b"abc").unwrap();
        std::fs::write(dir.join("output"), b"").unwrap();
        Self(dir)
    }
    fn request(&self) -> ExtractionRequest {
        ExtractionRequest {
            input_path: self.0.join("input"),
            output_path: self.0.join("output"),
            kind: "txt".into(),
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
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
const OK: &str = "print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],type='completed',result=dict(sections=1,text_bytes=3,no_text=0,units=1))))";

#[tokio::test]
async fn actual_extraction_preserves_owned_inode_and_ignores_adjacent_code() {
    let files = Files::new();
    std::fs::write(
        files.0.join("json.py"),
        "raise RuntimeError('untrusted import')",
    )
    .unwrap();
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/src");
    let script = format!("import sys,runpy;sys.path.insert(0,{});runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')", serde_json::to_string(&source).unwrap());
    // Use the worktree venv interpreter; trusted worktree source is explicit.
    let supervisor = WorkerSupervisor::trusted_script(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("sidecar/.venv/bin/python"),
        script,
    )
    .unwrap();
    let output = std::fs::File::open(files.0.join("output")).unwrap();
    let before = output.metadata().unwrap().ino();
    let report = supervisor
        .extract(
            "job",
            "task",
            1,
            files.request(),
            Duration::from_secs(5),
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        (
            report.sections,
            report.text_bytes,
            report.no_text,
            report.units
        ),
        (1, 3, 0, 1)
    );
    assert_eq!(
        std::fs::metadata(files.0.join("output")).unwrap().ino(),
        before
    );
    let row: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(files.0.join("output")).unwrap()).unwrap();
    assert_eq!(
        row,
        serde_json::json!({"ordinal":0,"locator":{"kind":"lines","start":1,"end":1},"status":"ready","text":"abc"})
    );
    std::fs::write(files.0.join("output"), b"").unwrap();
    let mut mismatch = files.request();
    mismatch.sha256 = "0".repeat(64);
    let failure = supervisor
        .extract(
            "job",
            "task",
            1,
            mismatch,
            Duration::from_secs(5),
            ProbeCancellation::new(),
        )
        .await
        .unwrap_err();
    assert_eq!(failure.code, "extract_hash");
    assert!(!failure
        .message
        .contains(&files.0.to_string_lossy().to_string()));
    assert_eq!(std::fs::metadata(files.0.join("output")).unwrap().len(), 0);
}

#[tokio::test]
async fn extraction_responses_are_typed_bounded_and_identity_checked() {
    let files = Files::new();
    let good = fake(OK)
        .extract(
            "job",
            "task",
            1,
            files.request(),
            Duration::from_secs(3),
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(good.text_bytes, 3);
    for body in [
        OK.replace("sections=1", "sections=0"),
        OK.replace("sections=1", "sections=10001"),
        OK.replace("text_bytes=3", "text_bytes=16777217"),
        OK.replace("text_bytes=3", "text_bytes=True"),
        OK.replace("no_text=0", "no_text=1"),
        OK.replace("units=1", "units=0"),
        OK.replace("units=1", "units=1,extra=True"),
        OK.replace("r['job_id']", "'stale'"),
        OK.replace("r['attempt']", "2"),
        "print('{\"protocol\":1,\"protocol\":1}')".into(),
        "print('x'*65536)".into(),
        "print('{}\\n{}')".into(),
        "print(json.dumps(dict(protocol=1,job_id='job',task_id='task',attempt=1,type='completed',result=dict(worker='courses',operations=['probe']))))".into(),
    ] {
        assert!(fake(&body).extract("job", "task", 1, files.request(), Duration::from_secs(3), ProbeCancellation::new()).await.is_err(), "{body}");
    }
    let mut pdf = files.request();
    pdf.kind = "pdf".into();
    assert!(fake(&OK.replace("units=1", "units=2001"))
        .extract(
            "job",
            "task",
            1,
            pdf,
            Duration::from_secs(3),
            ProbeCancellation::new()
        )
        .await
        .is_err());
}

#[tokio::test]
async fn real_extraction_errors_are_actionable_fixed_rust_messages() {
    let files = Files::new();
    let python = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/.venv/bin/python");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/src");
    let script = format!("import sys,runpy;sys.path.insert(0,{});runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')", serde_json::to_string(&source).unwrap());
    let supervisor = WorkerSupervisor::trusted_script(python.clone(), script).unwrap();
    let fixture = "import sys,hashlib,io\nfrom pypdf import PdfWriter\nkind=sys.argv[2]\nif kind=='encrypted':\n w=PdfWriter();w.add_blank_page(width=100,height=100);w.encrypt('private');b=io.BytesIO();w.write(b);data=b.getvalue()\nelse:\n data=b'\\xff' if kind=='text' else b' \\n\\t'\nopen(sys.argv[1],'wb').write(data)\nprint(hashlib.sha256(data).hexdigest())";
    for (fixture_kind, kind, code, message) in [
        (
            "encrypted",
            "pdf",
            "extract_encrypted",
            "Encrypted PDF: import an unlocked copy",
        ),
        (
            "text",
            "txt",
            "extract_text",
            "Invalid text encoding or NUL bytes: import UTF-8 text without NUL bytes",
        ),
        (
            "empty",
            "txt",
            "extract_empty",
            "No extractable text: import a clearer supported document",
        ),
    ] {
        let result = std::process::Command::new(&python)
            .args(["-I", "-B", "-c", fixture])
            .arg(files.0.join("input"))
            .arg(fixture_kind)
            .current_dir(std::env::temp_dir())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let mut request = files.request();
        request.kind = kind.into();
        request.sha256 = String::from_utf8(result.stdout).unwrap().trim().into();
        let failure = supervisor
            .extract(
                "job",
                "task",
                1,
                request,
                Duration::from_secs(5),
                ProbeCancellation::new(),
            )
            .await
            .unwrap_err();
        assert_eq!(failure.code, code);
        assert_eq!(failure.message, message);
    }
}

#[tokio::test]
async fn diagnostics_are_whitelisted_only_for_extraction_and_never_echoed() {
    let files = Files::new();
    for (diagnostic, expected) in [
        ("encrypted", "extract_encrypted"),
        ("sensitive/source/path", "worker_error"),
    ] {
        let body = format!("print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],type='error',error=dict(code={},message='sensitive source and stacktrace'))))", serde_json::to_string(diagnostic).unwrap());
        let supervisor = fake(&body);
        let failure = supervisor
            .extract(
                "job",
                "task",
                1,
                files.request(),
                Duration::from_secs(3),
                ProbeCancellation::new(),
            )
            .await
            .unwrap_err();
        assert_eq!(failure.code, expected);
        assert!(!failure.message.contains("sensitive"));
        let failure = supervisor
            .probe(
                "job",
                "task",
                1,
                Duration::from_secs(3),
                ProbeCancellation::new(),
            )
            .await
            .unwrap_err();
        assert_eq!(failure.code, "worker_error");
        assert!(!failure.message.contains("sensitive"));
    }
}

#[tokio::test]
async fn supervisor_rejects_nonempty_alias_symlink_fifo_and_missing_caps() {
    let files = Files::new();
    let supervisor = fake(OK);
    let input_link = files.0.join("input_link");
    std::os::unix::fs::symlink(files.0.join("input"), &input_link).unwrap();
    let output_link = files.0.join("output_link");
    std::os::unix::fs::symlink(files.0.join("output"), &output_link).unwrap();
    let fifo = files.0.join("fifo");
    let fifo_c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
    for (input, output) in [
        (input_link, files.0.join("output")),
        (files.0.join("input"), output_link),
        (files.0.join("input"), files.0.join("input")),
        (files.0.join("input"), files.0.join("missing")),
        (fifo.clone(), files.0.join("output")),
        (files.0.join("input"), fifo),
    ] {
        let mut request = files.request();
        request.input_path = input;
        request.output_path = output;
        let failure = supervisor
            .extract(
                "job",
                "task",
                1,
                request,
                Duration::from_secs(3),
                ProbeCancellation::new(),
            )
            .await
            .unwrap_err();
        assert_eq!(failure.code, "extract_file");
        assert_eq!(std::fs::read(files.0.join("input")).unwrap(), b"abc");
    }
    std::fs::write(files.0.join("output"), b"preserve").unwrap();
    assert_eq!(
        supervisor
            .extract(
                "job",
                "task",
                1,
                files.request(),
                Duration::from_secs(3),
                ProbeCancellation::new()
            )
            .await
            .unwrap_err()
            .code,
        "extract_file"
    );
    assert_eq!(std::fs::read(files.0.join("output")).unwrap(), b"preserve");
}

#[tokio::test]
async fn closed_parent_stdio_does_not_collide_with_extraction_capabilities() {
    const CHILD: &str = "CCIE_TEST_CLOSED_STDIO";
    if std::env::var_os(CHILD).is_none() {
        let logs = Files::new();
        let log = logs.0.join("closed-stdio-result");
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "closed_parent_stdio_does_not_collide_with_extraction_capabilities",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("CCIE_TEST_CLOSED_STDIO_LOG", &log)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "status={} stderr={} result={}",
            result.status,
            String::from_utf8_lossy(&result.stderr),
            std::fs::read_to_string(log).unwrap_or_default()
        );
        return;
    }
    let files = Files::new();
    // Only this disposable test child loses stdio, never the main test runner.
    unsafe {
        libc::close(0);
        libc::close(1);
        libc::close(2);
    }
    let body = format!("import os,stat\na=int(os.environ['CCIE_COURSE_INPUT_FD']);b=int(os.environ['CCIE_COURSE_OUTPUT_FD'])\nassert a>=3 and b>=3 and a!=b\nassert stat.S_ISREG(os.fstat(a).st_mode) and stat.S_ISREG(os.fstat(b).st_mode)\nassert os.read(a,3)==b'abc'\n{OK}");
    let status = fake(&body)
        .extract(
            "job",
            "task",
            1,
            files.request(),
            Duration::from_secs(3),
            ProbeCancellation::new(),
        )
        .await;
    // Missing executables must still fail closed. Darwin std::process can
    // surface exec failure as EOF/protocol failure when all parent stdio is
    // closed; do not claim exact spawn-error classification in that case.
    let unavailable =
        WorkerSupervisor::trusted_script(files.0.join("missing-python"), String::new())
            .unwrap()
            .extract(
                "job",
                "task",
                1,
                files.request(),
                Duration::from_secs(3),
                ProbeCancellation::new(),
            )
            .await
            .unwrap_err();
    let success = status.is_ok()
        && matches!(
            unavailable.code.as_str(),
            "worker_unavailable" | "worker_protocol"
        );
    std::fs::write(
        std::env::var_os("CCIE_TEST_CLOSED_STDIO_LOG").unwrap(),
        format!("result={status:?} missing={unavailable:?}"),
    )
    .unwrap();
    drop(files);
    std::process::exit(if success { 0 } else { 1 });
}

#[tokio::test]
async fn extraction_cancellation_deadline_and_request_rejection() {
    let files = Files::new();
    let slow = fake("time.sleep(60)");
    assert_eq!(
        slow.extract(
            "job",
            "task",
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
    assert!(!cancel.is_cancelled());
    cancel.cancel();
    assert!(cancel.is_cancelled());
    assert_eq!(
        slow.extract(
            "job",
            "task",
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
    let mut invalid = files.request();
    invalid.kind = "docx".into();
    assert_eq!(
        slow.extract(
            "job",
            "task",
            1,
            invalid,
            Duration::from_secs(3),
            ProbeCancellation::new()
        )
        .await
        .unwrap_err()
        .code,
        "worker_request"
    );
}
