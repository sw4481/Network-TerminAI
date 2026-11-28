#![cfg(unix)]
//! Explicit opt-in tests for the actual native worker. The executable may be the
//! app or a small runner invoking the real audio_worker::run; no mocked inference.
use ccie_terminal_lib::courses::{
    artifacts::Artifact,
    runtime::CourseRuntime,
    sources::CourseSources,
    store::{CoverageMode, Intake, Locator, SourceKind, SourceQuality, SourceWarning},
    worker::{ProbeCancellation, WorkerSupervisor},
};
use parking_lot::Mutex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::Write,
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::Arc,
    time::Duration,
};

fn configured(name: &str) -> PathBuf {
    let path =
        PathBuf::from(std::env::var_os(name).expect("explicit authorized test configuration"));
    assert!(path.is_absolute());
    path
}
fn executable() -> PathBuf {
    configured("COURSES_AUDIO_TEST_EXECUTABLE")
}
fn model() -> PathBuf {
    configured("COURSES_AUDIO_TEST_MODEL")
}
fn fixture() -> PathBuf {
    configured("COURSES_AUDIO_TEST_WAV")
}
fn digest(path: &Path) -> String {
    format!("{:x}", Sha256::digest(std::fs::read(path).unwrap()))
}
fn open(db: &Path) -> Arc<CourseRuntime> {
    let conn = rusqlite::Connection::open(db).unwrap();
    conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    for sql in [
        include_str!("../migrations/V0102__courses.sql"),
        include_str!("../migrations/V0103__course_execution.sql"),
        include_str!("../migrations/V0104__course_sources.sql"),
        include_str!("../migrations/V0105__course_crawls.sql"),
        include_str!("../migrations/V0106__course_analysis_progress.sql"),
        include_str!("../migrations/V0107__course_workspace_jobs.sql"),
    ] {
        conn.execute_batch(sql).unwrap();
    }
    Arc::new(CourseRuntime::open(Arc::new(Mutex::new(conn)), db).unwrap())
}
fn course(runtime: &CourseRuntime) -> String {
    runtime
        .store
        .create(
            "Local audio",
            Intake {
                baseline: String::new(),
                goals: "VLAN".into(),
                study_minutes: 30,
                mode: CoverageMode::Concise,
                generate_videos: false,
            },
        )
        .unwrap()
        .id
}
fn importer(runtime: Arc<CourseRuntime>, model: PathBuf) -> CourseSources {
    CourseSources::new(
        runtime,
        WorkerSupervisor::native_audio(executable(), model).unwrap(),
    )
}

#[tokio::test]
#[ignore = "requires authorized local speech/model and actual native worker executable"]
async fn real_native_import_preserves_timestamped_partial_evidence_and_original() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = open(&temp.path().join("courses.db"));
    let id = course(&runtime);
    let path = temp.path().join("lesson.wav");
    std::fs::copy(fixture(), &path).unwrap();
    let expected = digest(&path);
    let source = importer(runtime.clone(), model())
        .import_file(
            &id,
            "VLAN narration",
            SourceKind::Audio,
            &path,
            Duration::from_secs(90),
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(source.quality, SourceQuality::Partial);
    assert_eq!(source.metadata.sha256, expected);
    assert_eq!(
        source.metadata.warnings,
        vec![SourceWarning::MachineTranscript]
    );
    let rows = runtime.store.get_source_sections(&source.id).unwrap();
    assert!(!rows.is_empty());
    let mut previous = (0, 0);
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.ordinal, index as u32);
        let Locator::Time { start_ms, end_ms } = row.locator else {
            panic!("expected media evidence")
        };
        assert!(
            start_ms < end_ms && end_ms <= 10_450 && start_ms >= previous.0 && end_ms >= previous.1
        );
        assert_eq!(
            source.evidence_id(row.ordinal),
            format!("{}:{index}", source.id)
        );
        previous = (start_ms, end_ms);
    }
    assert!(rows
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .contains("vlan"));
    assert_eq!(runtime.store.get_source(&source.id).unwrap(), source);
    assert_eq!(
        runtime.store.list_sources(&id).unwrap(),
        vec![source.clone()]
    );
    std::fs::write(&path, b"changed original after import").unwrap();
    runtime
        .assets
        .verify(&Artifact {
            sha256: expected,
            bytes: source.metadata.bytes,
        })
        .unwrap();
    assert_eq!(runtime.store.get_source_sections(&source.id).unwrap(), rows);
}

#[tokio::test]
#[ignore = "requires authorized local speech/model and actual native worker executable"]
async fn failed_deadline_cancel_and_drop_do_not_attach_and_fresh_retry_works() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = open(&temp.path().join("courses.db"));
    let id = course(&runtime);
    let initial = runtime.store.get(&id).unwrap().revision;
    let bad = temp.path().join("private-model-path-canary");
    std::fs::write(&bad, b"corrupt").unwrap();
    assert!(importer(runtime.clone(), bad)
        .import_file(
            &id,
            "Bad model",
            SourceKind::Audio,
            &fixture(),
            Duration::from_secs(30),
            ProbeCancellation::new()
        )
        .await
        .is_err());
    let service = Arc::new(importer(runtime.clone(), model()));
    assert!(service
        .import_file(
            &id,
            "Deadline",
            SourceKind::Audio,
            &fixture(),
            Duration::from_millis(30),
            ProbeCancellation::new()
        )
        .await
        .is_err());
    let cancel = ProbeCancellation::new();
    let fixture_path = fixture();
    let cancelled = service.import_file(
        &id,
        "Cancelled",
        SourceKind::Audio,
        &fixture_path,
        Duration::from_secs(90),
        cancel.clone(),
    );
    tokio::pin!(cancelled);
    tokio::select! {
        result = &mut cancelled => panic!("unexpected early completion: {result:?}"),
        _ = tokio::time::sleep(Duration::from_millis(30)) => cancel.cancel(),
    }
    assert!(cancelled.await.is_err());
    {
        let dropped = service.import_file(
            &id,
            "Dropped",
            SourceKind::Audio,
            &fixture_path,
            Duration::from_secs(90),
            ProbeCancellation::new(),
        );
        tokio::pin!(dropped);
        tokio::select! {
            result = &mut dropped => panic!("unexpected early completion: {result:?}"),
            _ = tokio::time::sleep(Duration::from_millis(30)) => {},
        }
        // Dropping this polled future cancels the actual in-flight import.
    }
    assert!(runtime.store.list_sources(&id).unwrap().is_empty());
    assert_eq!(runtime.store.get(&id).unwrap().revision, initial);
    let successful = service
        .import_file(
            &id,
            "Retry",
            SourceKind::Audio,
            &fixture(),
            Duration::from_secs(90),
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(successful.quality, SourceQuality::Partial);
    assert_eq!(runtime.store.list_sources(&id).unwrap().len(), 1);
    // These are real scope failures but deliberately make no claim about the
    // precise native instruction at which the supervisor killed each child.
}

fn request(canary: &Path) -> Value {
    json!({"protocol":1,"job_id":"audio_test","task_id":"extract","attempt":1,
        "operation":"extract_audio","source":{"path":canary,"kind":"audio","sha256":digest(&fixture())},
        "output_path":canary})
}
fn direct(request: &[u8], capabilities: Option<(&File, &File)>, model: Option<&Path>) -> Output {
    let mut command = Command::new(executable());
    command
        .arg("--course-audio-worker")
        .env_clear()
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(model) = model {
        command.env("CCIE_COURSE_AUDIO_MODEL", model);
    }
    if let Some((input, output)) = capabilities {
        let (input, output) = (input.as_raw_fd(), output.as_raw_fd());
        command
            .env("CCIE_COURSE_INPUT_FD", input.to_string())
            .env("CCIE_COURSE_OUTPUT_FD", output.to_string());
        // SAFETY: only async-signal-safe fcntl operations in the child's pre-exec.
        // Parent descriptors retain CLOEXEC; only this child's copies are inherited.
        unsafe {
            command.pre_exec(move || {
                for fd in [input, output] {
                    if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
    }
    let mut child = command.spawn().unwrap();
    child.stdin.take().unwrap().write_all(request).unwrap();
    child.wait_with_output().unwrap()
}
fn wire(value: Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(&value).unwrap();
    bytes.push(b'\n');
    bytes
}
fn diagnostic(output: Output, code: &str) {
    assert!(
        output.stderr.is_empty(),
        "native stderr must not leak paths/content"
    );
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["type"], "error");
    assert_eq!(response["error"]["code"], code);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!text.contains("private-model-path-canary"));
    assert!(!text.contains("canary-unmodified"));
}

#[test]
#[ignore = "requires authorized local speech/model and actual native worker executable"]
fn native_worker_capabilities_and_fixed_private_errors() {
    let temp = tempfile::tempdir().unwrap();
    let canary = temp.path().join("canary-unmodified");
    std::fs::write(&canary, b"DO NOT TRUNCATE").unwrap();
    let source = File::open(fixture()).unwrap();
    let output = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(temp.path().join("output"))
        .unwrap();
    let r = wire(request(&canary));
    diagnostic(direct(&r, None, Some(&model())), "file");
    diagnostic(direct(&r, Some((&source, &output)), None), "assets");
    let corrupt = temp.path().join("private-model-path-canary");
    std::fs::write(&corrupt, b"not-whisper").unwrap();
    diagnostic(
        direct(&r, Some((&source, &output)), Some(&corrupt)),
        "assets",
    );
    diagnostic(direct(&r, Some((&source, &source)), Some(&model())), "file");
    let occupied = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&canary)
        .unwrap();
    diagnostic(
        direct(&r, Some((&source, &occupied)), Some(&model())),
        "file",
    );
    for malformed in [b"{}\n".as_slice(), b"{}\n{}\n", b"not-json\n"] {
        let result = direct(malformed, Some((&source, &output)), Some(&model()));
        assert!(!result.status.success());
        assert!(result.stdout.is_empty() && result.stderr.is_empty());
    }
    assert_eq!(std::fs::read(&canary).unwrap(), b"DO NOT TRUNCATE");
    assert_eq!(output.metadata().unwrap().len(), 0);
    // With valid capabilities, source-supplied paths are still ignored. This
    // success would fail if the child read the canary instead of its input FD.
    let result = direct(&r, Some((&source, &output)), Some(&model()));
    assert!(result.status.success());
    assert!(result.stderr.is_empty());
    let result: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(result["type"], "completed");
    assert_eq!(result["result"]["units"], 10450);
    assert_eq!(std::fs::read(&canary).unwrap(), b"DO NOT TRUNCATE");
    assert!(output.metadata().unwrap().len() > 0);
}
