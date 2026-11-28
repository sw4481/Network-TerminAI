//! Opt-in varied public-domain text, derived 800-page PDF; no model or original-edition fidelity claim.
#![cfg(unix)]
use ccie_terminal_lib::courses::{
    artifacts::Artifact,
    runtime::CourseRuntime,
    sources::CourseSources,
    store::{CoverageMode, Intake, Locator, SourceKind, SourceQuality},
    worker::{ProbeCancellation, WorkerSupervisor},
};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

fn rss(who: libc::c_int) -> u64 {
    let mut value: libc::rusage = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { libc::getrusage(who, &mut value) }, 0);
    let bytes = value.ru_maxrss.max(0) as u64;
    if cfg!(target_os = "macos") {
        bytes
    } else {
        bytes * 1024
    }
}

#[tokio::test]
#[ignore = "requires explicitly prepared public-domain PDF and independent expected hashes"]
async fn all_eight_hundred_varied_pages_survive_actual_isolated_import_and_reopen() {
    let fixture = PathBuf::from(
        std::env::var_os("COURSE_LARGE_DOCUMENT_DIR").expect("authorized derived fixture"),
    );
    let expected: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("expected.json")).unwrap()).unwrap();
    assert_eq!(expected["pages"], 800);
    assert_eq!(
        expected["git_blob"],
        "250c4d9b680f9d14b26900aea0e5fa999b15806a"
    );
    let hashes = expected["normalized_page_sha256"].as_array().unwrap();
    assert_eq!(hashes.len(), 800);
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("courses.db");
    let runtime = Arc::new(
        CourseRuntime::open(
            Arc::new(Mutex::new(
                ccie_terminal_lib::db::open_and_migrate(&db).unwrap(),
            )),
            &db,
        )
        .unwrap(),
    );
    let course = runtime
        .store
        .create(
            "Public-domain varied-text acceptance",
            Intake {
                baseline: "No prior study".into(),
                goals: "Inventory the complete public-domain text".into(),
                study_minutes: 60,
                mode: CoverageMode::Full,
                generate_videos: false,
            },
        )
        .unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/src");
    let script = format!("import sys,runpy;sys.path.insert(0,{});runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')", serde_json::to_string(&root).unwrap());
    let python = PathBuf::from(
        std::env::var_os("COURSE_TEST_PYTHON").expect("trusted isolated-worker Python"),
    );
    let importer = CourseSources::new(
        runtime.clone(),
        WorkerSupervisor::trusted_script(python, script).unwrap(),
    );
    let start = Instant::now();
    let source = importer
        .import_file(
            &course.id,
            "War and Peace: derived 800-page fixture",
            SourceKind::Pdf,
            &fixture.join("war-and-peace-800.pdf"),
            Duration::from_secs(240),
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    let elapsed_ms = start.elapsed().as_millis();
    let child_peak_rss_bytes = rss(libc::RUSAGE_CHILDREN);
    let parent_peak_rss_bytes = rss(libc::RUSAGE_SELF);
    assert_eq!(source.quality, SourceQuality::Ready);
    assert_eq!(source.sections, 800);
    assert_eq!(
        source.metadata.sha256,
        expected["pdf_sha256"].as_str().unwrap()
    );
    assert_eq!(
        source.metadata.bytes,
        expected["pdf_bytes"].as_u64().unwrap()
    );
    runtime
        .assets
        .verify(&Artifact {
            sha256: source.metadata.sha256.clone(),
            bytes: source.metadata.bytes,
        })
        .unwrap();
    let sections = runtime.store.get_source_sections(&source.id).unwrap();
    assert_eq!(sections.len(), 800);
    let mut all_text = String::new();
    for (index, section) in sections.iter().enumerate() {
        assert_eq!(section.ordinal as usize, index);
        assert_eq!(
            section.locator,
            Locator::Pdf {
                page: index as u32 + 1
            }
        );
        let text = section
            .text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            format!("{:x}", Sha256::digest(text.as_bytes())),
            hashes[index].as_str().unwrap(),
            "physical page {} changed",
            index + 1
        );
        if index != 0 {
            all_text.push(' ');
        }
        all_text.push_str(&text);
    }
    assert_eq!(
        format!("{:x}", Sha256::digest(all_text.as_bytes())),
        expected["normalized_text_sha256"].as_str().unwrap()
    );
    println!(
        "LARGE_DOCUMENT_ACCEPTANCE {}",
        serde_json::json!({
            "pages":800,"input_pdf_bytes":source.metadata.bytes,"normalized_text_bytes":all_text.len(),
            "words":expected["words"],"elapsed_import_ms":elapsed_ms,"observed_child_peak_rss_bytes":child_peak_rss_bytes,
            "observed_parent_peak_rss_bytes":parent_peak_rss_bytes,
            "boundary":"derived pagination, ASCII varied public-domain text; no OCR/table/original-layout/model-quality/native-app proof"
        })
    );
    let source_id = source.id.clone();
    drop(importer);
    drop(runtime);
    let reopened = CourseRuntime::open(
        Arc::new(Mutex::new(
            ccie_terminal_lib::db::open_and_migrate(&db).unwrap(),
        )),
        &db,
    )
    .unwrap();
    assert_eq!(
        reopened
            .store
            .get_source_sections(&source_id)
            .unwrap()
            .len(),
        800
    );
    assert_eq!(
        reopened.store.list_sources(&course.id).unwrap()[0].id,
        source_id
    );
}
