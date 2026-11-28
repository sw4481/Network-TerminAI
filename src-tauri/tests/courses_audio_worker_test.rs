use ccie_terminal_lib::courses::worker::{ExtractionRequest, ProbeCancellation, WorkerSupervisor};
use std::{io::Write, path::PathBuf, time::Duration};

#[tokio::test]
async fn audio_report_preserves_duration_and_requires_transcript_warning() {
    for (warnings, valid) in [("[\"machine_transcript\"]", true), ("[]", false)] {
        let script = format!(
            r#"
import json,sys
r=json.load(sys.stdin)
assert r['operation']=='extract_audio'
print(json.dumps(dict(type='completed',protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],result=dict(sections=1,text_bytes=5,no_text=0,units=1000,warnings={warnings},extractor_version='whisper-base-en-pcm16-16k-v1:a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002'))))
"#
        );
        let worker =
            WorkerSupervisor::trusted_script(PathBuf::from("/usr/bin/python3"), script).unwrap();
        let mut input = tempfile::NamedTempFile::new().unwrap();
        input.write_all(b"RIFF fixture").unwrap();
        let output = tempfile::NamedTempFile::new().unwrap();
        let result = worker
            .extract(
                "audio-job",
                "audio-task",
                1,
                ExtractionRequest {
                    input_path: input.path().to_owned(),
                    output_path: output.path().to_owned(),
                    kind: "audio".into(),
                    sha256: "a".repeat(64),
                },
                Duration::from_secs(5),
                ProbeCancellation::new(),
            )
            .await;
        assert_eq!(result.is_ok(), valid, "{result:?}");
        if let Ok(report) = result {
            assert_eq!(report.units, 1000);
        }
    }
}

#[tokio::test]
async fn worker_can_be_spawned_on_the_apps_multithread_runtime() {
    let worker = WorkerSupervisor::trusted_script(PathBuf::from("/usr/bin/python3"), r#"
import json,sys
r=json.load(sys.stdin)
print(json.dumps(dict(type='completed',protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],result=dict(worker='courses',operations=['probe']))))
"#.into()).unwrap();
    let result = tokio::spawn(async move {
        worker
            .probe(
                "audio-job",
                "send-check",
                1,
                Duration::from_secs(5),
                ProbeCancellation::new(),
            )
            .await
    })
    .await
    .unwrap();
    assert!(result.is_ok(), "{result:?}");
}
