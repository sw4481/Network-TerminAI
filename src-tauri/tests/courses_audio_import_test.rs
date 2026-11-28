#![cfg(unix)]
use ccie_terminal_lib::courses::{
    runtime::CourseRuntime,
    sources::CourseSources,
    store::*,
    worker::{ProbeCancellation, WorkerSupervisor},
};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
const VERSION: &str =
    "whisper-base-en-pcm16-16k-v1:a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002";
const DEADLINE: Duration = Duration::from_secs(10);
fn runtime(path: &Path) -> Arc<CourseRuntime> {
    Arc::new(
        CourseRuntime::open(
            Arc::new(Mutex::new(
                ccie_terminal_lib::db::open_and_migrate(path).unwrap(),
            )),
            path,
        )
        .unwrap(),
    )
}
fn course(runtime: &CourseRuntime) -> String {
    runtime
        .store
        .create(
            "Audio",
            Intake {
                baseline: "".into(),
                goals: "BGP".into(),
                study_minutes: 30,
                mode: CoverageMode::Concise,
                generate_videos: false,
            },
        )
        .unwrap()
        .id
}
fn wav() -> Vec<u8> {
    let mut bytes = b"RIFF".to_vec();
    bytes.extend_from_slice(&32036_u32.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&16000_u32.to_le_bytes());
    bytes.extend_from_slice(&32000_u32.to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&16_u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&32000_u32.to_le_bytes());
    bytes.resize(32044, 0);
    bytes
}
fn rows(ranges: &[(u64, u64)]) -> Vec<Value> {
    ranges.iter().enumerate().map(|(ordinal,(start,end))| json!({"ordinal":ordinal,"locator":{"kind":"time","start_ms":start,"end_ms":end},"status":"ready","text":"BGP"})).collect()
}
fn report(rows: &[Value]) -> Value {
    json!({"sections":rows.len(),"text_bytes":rows.len()*3,"no_text":0,"units":1000,"extractor_version":VERSION,"warnings":["machine_transcript"]})
}
fn worker(rows: &[Value], report: &Value, prelude: &str) -> WorkerSupervisor {
    let python = std::env::var_os("COURSE_TEST_PYTHON")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .join("sidecar/.venv/bin/python")
        });
    let script = format!("import sys,json,os,time\nr=json.loads(sys.stdin.readline())\nassert r['operation']=='extract_audio'\n{prelude}\nrows=json.loads({rows:?})\nwith os.fdopen(os.dup(int(os.environ['CCIE_COURSE_OUTPUT_FD'])),'w') as output:\n for row in rows: output.write(json.dumps(row)+'\\n')\nprint(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],type='completed',result=json.loads({report:?}))))", rows=serde_json::to_string(rows).unwrap(), report=report.to_string());
    WorkerSupervisor::trusted_script(python, script).unwrap()
}
#[tokio::test]
async fn malformed_audio_rows_and_reports_never_attach_or_advance_revision() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = runtime(&dir.path().join("courses.db"));
    let id = course(&runtime);
    let path = dir.path().join("lecture.wav");
    std::fs::write(&path, wav()).unwrap();
    let good = rows(&[(0, 1000)]);
    let mut bad_count = report(&good);
    bad_count["sections"] = json!(2);
    let mut no_warning = report(&good);
    no_warning["warnings"] = json!([]);
    let mut invalid_units = report(&good);
    invalid_units["units"] = json!(600001);
    let mut cases = vec![
        (good.clone(), bad_count),
        (good.clone(), no_warning),
        (good.clone(), invalid_units),
    ];
    for ranges in [
        vec![(0, 1001)],
        vec![(20, 20)],
        vec![(20, 10)],
        vec![(100, 200), (99, 300)],
    ] {
        let rows = rows(&ranges);
        cases.push((rows.clone(), report(&rows)));
    }
    let mut wrong_type = good.clone();
    wrong_type[0]["locator"] = json!({"kind":"lines","start":1,"end":2});
    cases.push((wrong_type, report(&good)));
    for (rows, report) in cases {
        let importer = CourseSources::new(runtime.clone(), worker(&rows, &report, ""));
        assert!(
            importer
                .import_file(
                    &id,
                    "Malformed",
                    SourceKind::Audio,
                    &path,
                    DEADLINE,
                    ProbeCancellation::new()
                )
                .await
                .is_err(),
            "{rows:?} {report}"
        );
        assert_eq!(runtime.store.get(&id).unwrap().revision, 1);
        assert!(runtime.store.list_sources(&id).unwrap().is_empty());
    }
}
async fn wait_for(path: &Path) {
    tokio::time::timeout(DEADLINE, async {
        while !path.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("fake worker must reach its deterministic handoff");
}
#[tokio::test]
async fn cancelled_and_stale_audio_imports_do_not_attach() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = runtime(&dir.path().join("courses.db"));
    let path = dir.path().join("lecture.wav");
    std::fs::write(&path, wav()).unwrap();
    for cancel_import in [true, false] {
        let id = course(&runtime);
        let marker = dir.path().join(format!("ready-{cancel_import}"));
        let release = dir.path().join(format!("release-{cancel_import}"));
        let prelude = format!(
            "open({marker:?},'w').close()\nwhile not os.path.exists({release:?}): time.sleep(0.01)",
            marker = marker.to_str().unwrap(),
            release = release.to_str().unwrap()
        );
        let rows = rows(&[(0, 1000)]);
        let importer = CourseSources::new(runtime.clone(), worker(&rows, &report(&rows), &prelude));
        let cancel = ProbeCancellation::new();
        let child_cancel = cancel.clone();
        let import = importer.import_file(
            &id,
            "Delayed",
            SourceKind::Audio,
            &path,
            DEADLINE,
            child_cancel,
        );
        let race = async {
            wait_for(&marker).await;
            if cancel_import {
                cancel.cancel();
                1
            } else {
                let intake = runtime.store.get(&id).unwrap().intake;
                runtime
                    .store
                    .save_plan(&id, intake, json!({"lesson":"new revision"}))
                    .unwrap();
                std::fs::write(&release, b"release").unwrap();
                2
            }
        };
        let (result, revision) = tokio::join!(import, race);
        let error = result.unwrap_err();
        assert!(
            error.to_string().contains(if cancel_import {
                "cancelled"
            } else {
                "course revision changed during source transcription"
            }),
            "{error:#}"
        );
        assert_eq!(runtime.store.get(&id).unwrap().revision, revision);
        assert!(runtime.store.list_sources(&id).unwrap().is_empty());
    }
}
#[tokio::test]
async fn video_without_trusted_decoder_rejects_before_opening_selected_path() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = runtime(&dir.path().join("courses.db"));
    let id = course(&runtime);
    let rows = rows(&[(0, 1000)]);
    let importer = CourseSources::new(runtime.clone(), worker(&rows, &report(&rows), ""));
    let error = importer
        .import_file(
            &id,
            "Video",
            SourceKind::Video,
            &dir.path().join("missing.mp4"),
            DEADLINE,
            ProbeCancellation::new(),
        )
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Trusted source decoder configuration is unavailable"),
        "{error:#}"
    );
    assert_eq!(runtime.store.get(&id).unwrap().revision, 1);
}
#[tokio::test]
async fn fd_backed_audio_transcript_attaches_partial_timestamped_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("courses.db");
    let runtime = runtime(&db);
    let id = course(&runtime);
    let path = dir.path().join("lecture.wav");
    std::fs::write(&path, wav()).unwrap();
    // Silence gaps need not be covered; repeated starts and decreasing ends are valid.
    let rows = rows(&[(0, 500), (0, 500), (100, 200), (900, 1000)]);
    let importer = CourseSources::new(runtime.clone(), worker(&rows, &report(&rows), ""));
    let source = importer
        .import_file(
            &id,
            "Lecture",
            SourceKind::Audio,
            &path,
            DEADLINE,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(source.quality, SourceQuality::Partial);
    assert_eq!(
        source.metadata.warnings,
        vec![SourceWarning::MachineTranscript]
    );
    assert_eq!(source.metadata.extractor_version, VERSION);
    assert_eq!(source.metadata.bytes, 32044);
    assert_eq!(
        runtime.store.list_sources(&id).unwrap(),
        vec![source.clone()]
    );
    assert_eq!(runtime.store.get_source(&source.id).unwrap(), source);
    let sections = runtime.store.get_source_sections(&source.id).unwrap();
    assert_eq!(serde_json::to_value(&sections).unwrap(), json!(rows));
    assert_eq!(source.evidence_id(2), format!("{}:2", source.id));
    assert_eq!(runtime.store.get(&id).unwrap().revision, 2);
}
