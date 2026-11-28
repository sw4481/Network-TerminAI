#![cfg(unix)]
use ccie_terminal_lib::courses::worker::{ExtractionRequest, ProbeCancellation, WorkerSupervisor};
use std::{path::PathBuf, time::Duration};
const TABLE: &str =
    "docling-2.150.1-tables-v2:2a7d6c924b3cd12fb99a09280ca9c33a89c5d60b93253617d2e088c1a40374d9";
#[tokio::test]
async fn table_identity_is_accepted_only_for_advanced_pdf() {
    for (kind, version, accepted) in [
        ("pdf", TABLE, true),
        ("docx", TABLE, false),
        ("pdf", "docling-2.150.1-v1", true),
        ("docx", "docling-2.150.1-v1", true),
        ("pdf", "docling-2.150.1-tables-v2:unverified", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("input");
        let output = dir.path().join("output");
        std::fs::write(&input, b"source").unwrap();
        std::fs::write(&output, b"").unwrap();
        let python = std::env::var_os("COURSE_TEST_PYTHON")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/usr/bin/python3"));
        let script = format!("import sys,json\nr=json.loads(sys.stdin.readline())\nprint(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],type='completed',result=dict(sections=1,text_bytes=1,no_text=0,units=1,warnings=[],extractor_version={}))))", serde_json::to_string(version).unwrap());
        let worker = WorkerSupervisor::trusted_script(python, script).unwrap();
        let result = worker
            .extract_docling(
                "import",
                "extract",
                1,
                ExtractionRequest {
                    input_path: input,
                    output_path: output,
                    kind: kind.into(),
                    sha256: "0".repeat(64),
                },
                None,
                Duration::from_secs(5),
                ProbeCancellation::new(),
            )
            .await;
        assert_eq!(result.is_ok(), accepted, "{kind}: {version}: {result:?}");
    }
}
