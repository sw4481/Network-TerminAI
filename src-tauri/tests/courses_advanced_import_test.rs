#![cfg(unix)]
use ccie_terminal_lib::courses::{
    runtime::CourseRuntime,
    sources::{detect_source_kind, CourseSources},
    store::{
        CoverageMode, Intake, Locator, SectionStatus, SourceDraft, SourceKind, SourceQuality,
        SourceSection, SourceWarning,
    },
    worker::{ProbeCancellation, WorkerSupervisor, DOCLING_EXTRACTOR_VERSION},
};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
const DEADLINE: Duration = Duration::from_secs(180);
fn open(path: &Path) -> Arc<CourseRuntime> {
    let conn = rusqlite::Connection::open(path).unwrap();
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
    Arc::new(CourseRuntime::open(Arc::new(Mutex::new(conn)), path).unwrap())
}
fn course(r: &CourseRuntime) -> String {
    r.store
        .create(
            "Advanced",
            Intake {
                baseline: String::new(),
                goals: "Routing".into(),
                study_minutes: 30,
                mode: CoverageMode::Concise,
                generate_videos: false,
            },
        )
        .unwrap()
        .id
}
fn python() -> PathBuf {
    std::env::var_os("COURSE_TEST_PYTHON")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/bin/python3"))
}
fn worker(body: String) -> WorkerSupervisor {
    WorkerSupervisor::trusted_script(python(), body).unwrap()
}
fn bootstrap() -> String {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/src");
    format!("import sys,runpy;sys.path.insert(0,{});runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')",serde_json::to_string(&source).unwrap())
}
fn section(ordinal: u32, locator: Locator, text: &str) -> SourceSection {
    SourceSection {
        ordinal,
        locator,
        status: if text.is_empty() {
            SectionStatus::NoText
        } else {
            SectionStatus::Ready
        },
        text: text.into(),
    }
}
fn typed_worker(
    rows: &[SourceSection],
    units: u32,
    warnings: Value,
    version: &str,
) -> WorkerSupervisor {
    let output = rows
        .iter()
        .map(|r| serde_json::to_string(r).unwrap() + "\n")
        .collect::<String>();
    let report = json!({"sections":rows.len(),"units":units,"text_bytes":rows.iter().map(|r|r.text.len()).sum::<usize>(),"no_text":rows.iter().filter(|r|r.status==SectionStatus::NoText).count(),"warnings":warnings,"extractor_version":version});
    worker(format!("import sys,json,os\nr=json.loads(sys.stdin.readline())\nassert r['operation']=='extract_docling'\nwith os.fdopen(os.dup(int(os.environ['CCIE_COURSE_OUTPUT_FD'])),'w') as f:f.write({})\nprint(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],type='completed',result=json.loads({}))))",serde_json::to_string(&output).unwrap(),serde_json::to_string(&report.to_string()).unwrap()))
}
#[test]
fn warnings_preserve_legacy_identity_when_empty_and_force_partial_when_present() {
    let dir = tempfile::tempdir().unwrap();
    let r = open(&dir.path().join("courses.db"));
    let id = course(&r);
    let legacy = format!(
        r#"{{"title":"Legacy","kind":"txt","origin":{{"kind":"local","display_name":"legacy.txt"}},"sha256":"{}","bytes":1,"extractor_version":"basic-v1"}}"#,
        "a".repeat(64)
    );
    let mut draft: SourceDraft = serde_json::from_str(&legacy).unwrap();
    assert!(draft.warnings.is_empty());
    assert_eq!(serde_json::to_string(&draft).unwrap(), legacy);
    let rows = vec![section(0, Locator::Lines { start: 1, end: 1 }, "x")];
    let old = r
        .store
        .attach_source(&id, 1, draft.clone(), rows.clone())
        .unwrap();
    let revision = r.store.get(&id).unwrap().revision;
    assert_eq!(
        r.store
            .attach_source(&id, revision, draft.clone(), rows.clone())
            .unwrap()
            .id,
        old.id
    );
    draft.warnings = vec![SourceWarning::NonTextContent];
    let new = r
        .store
        .attach_source(&id, revision, draft.clone(), rows.clone())
        .unwrap();
    assert_ne!(new.id, old.id);
    assert_eq!(new.quality, SourceQuality::Partial);
    assert!(r
        .store
        .get_source(&old.id)
        .unwrap()
        .metadata
        .warnings
        .is_empty());
    draft.warnings.push(SourceWarning::NonTextContent);
    assert!(r
        .store
        .attach_source(&id, r.store.get(&id).unwrap().revision, draft, rows)
        .is_err());
}
#[tokio::test]
async fn typed_report_fixtures_validate_spanning_pages_native_locators_warnings_and_tags() {
    let dir = tempfile::tempdir().unwrap();
    let r = open(&dir.path().join("courses.db"));
    let path = dir.path().join("fixture");
    std::fs::write(&path, "owned typed-report fixture; not a real OCR document").unwrap();
    let cases = vec![
        (
            SourceKind::Pdf,
            vec![
                section(0, Locator::PdfPages { pages: vec![1, 3] }, "spanning"),
                section(1, Locator::Pdf { page: 2 }, "middle"),
            ],
            3,
            json!(["unstructured_tables"]),
        ),
        (
            SourceKind::Docx,
            vec![
                section(
                    0,
                    Locator::Document {
                        block: 1,
                        heading: Some("Heading".into()),
                    },
                    "heading",
                ),
                section(
                    1,
                    Locator::Document {
                        block: 2,
                        heading: None,
                    },
                    "table",
                ),
            ],
            2,
            json!(["non_text_content"]),
        ),
        (
            SourceKind::Pptx,
            vec![
                section(0, Locator::Slide { slide: 1 }, "slide"),
                section(1, Locator::Slide { slide: 2 }, ""),
            ],
            2,
            json!([]),
        ),
        (
            SourceKind::Xlsx,
            vec![
                section(
                    0,
                    Locator::Sheet {
                        index: 1,
                        name: "Ports".into(),
                    },
                    "sheet",
                ),
                section(
                    1,
                    Locator::Sheet {
                        index: 2,
                        name: "Empty".into(),
                    },
                    "",
                ),
            ],
            2,
            json!(["spreadsheet_formulas_not_evaluated"]),
        ),
    ];
    for (kind, rows, units, warnings) in cases {
        let id = course(&r);
        let importer = CourseSources::with_docling(
            r.clone(),
            typed_worker(&rows, units, warnings, DOCLING_EXTRACTOR_VERSION),
            None,
        );
        let source = importer
            .import_file(
                &id,
                "Typed fixture",
                kind,
                &path,
                DEADLINE,
                ProbeCancellation::new(),
            )
            .await
            .unwrap();
        assert_eq!(source.quality, SourceQuality::Partial);
        assert_eq!(source.metadata.extractor_version, DOCLING_EXTRACTOR_VERSION);
        assert_eq!(r.store.get_source_sections(&source.id).unwrap(), rows);
    }
    let base = vec![section(0, Locator::Pdf { page: 1 }, "text")];
    for (rows, units, warnings, version) in [
        (
            vec![section(0, Locator::PdfPages { pages: vec![2, 1] }, "bad")],
            2,
            json!([]),
            DOCLING_EXTRACTOR_VERSION,
        ),
        (
            vec![section(0, Locator::PdfPages { pages: vec![1, 1] }, "bad")],
            1,
            json!([]),
            DOCLING_EXTRACTOR_VERSION,
        ),
        (base.clone(), 2, json!([]), DOCLING_EXTRACTOR_VERSION),
        (
            base.clone(),
            1,
            json!(["invented_warning"]),
            DOCLING_EXTRACTOR_VERSION,
        ),
        (base.clone(), 1, json!([]), "basic-v1"),
        (
            base,
            1,
            json!(["non_text_content", "non_text_content"]),
            DOCLING_EXTRACTOR_VERSION,
        ),
    ] {
        let id = course(&r);
        let importer = CourseSources::with_docling(
            r.clone(),
            typed_worker(&rows, units, warnings, version),
            None,
        );
        assert!(importer
            .import_file(
                &id,
                "Invalid fixture",
                SourceKind::Pdf,
                &path,
                DEADLINE,
                ProbeCancellation::new()
            )
            .await
            .is_err());
        assert_eq!(r.store.get(&id).unwrap().revision, 1);
        assert!(r.store.list_sources(&id).unwrap().is_empty());
    }
    let id = course(&r);
    let no_text = vec![section(0, Locator::Pdf { page: 1 }, "")];
    let importer = CourseSources::with_docling(
        r.clone(),
        typed_worker(&no_text, 1, json!([]), DOCLING_EXTRACTOR_VERSION),
        None,
    );
    let error = importer
        .import_file(
            &id,
            "Unreadable advanced fixture",
            SourceKind::Pdf,
            &path,
            DEADLINE,
            ProbeCancellation::new(),
        )
        .await
        .unwrap_err();
    assert!(error
        .to_string()
        .contains("No readable text after advanced extraction"));
    assert!(!error.to_string().contains("unsupported"));
    assert!(r.store.list_sources(&id).unwrap().is_empty());
}
#[test]
fn office_mime_requires_zip_magic() {
    for (mime, kind) in [
        (
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            SourceKind::Docx,
        ),
        (
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            SourceKind::Pptx,
        ),
        (
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            SourceKind::Xlsx,
        ),
    ] {
        assert_eq!(
            detect_source_kind(b"PK\x03\x04", Some(mime), "https://docs.example/download").unwrap(),
            kind
        );
        assert!(
            detect_source_kind(b"not zip", Some(mime), "https://docs.example/download").is_err()
        );
    }
}
fn generate_office(dir: &Path) {
    let script = r#"import sys
from pathlib import Path
from docx import Document
from pptx import Presentation
from openpyxl import Workbook
root=Path(sys.argv[1]);doc=Document();doc.add_heading('Routing',1);doc.add_paragraph('DOCX_SENTINEL OSPF adjacency');table=doc.add_table(rows=2,cols=2)
for row,values in zip(table.rows,[('Port','State'),('Gi1','up')]):
 for cell,value in zip(row.cells,values):cell.text=value
doc.save(root/'native.docx')
deck=Presentation();slide=deck.slides.add_slide(deck.slide_layouts[6]);slide.shapes.add_textbox(0,0,3000000,1000000).text='PPTX_SENTINEL BGP neighbors';deck.slides.add_slide(deck.slide_layouts[6]);deck.save(root/'native.pptx')
book=Workbook();book.active.title='Ports';book.active.append(['Interface','State']);book.active.append(['XLSX_SENTINEL','up']);book.active['C2']='=1+1';book.create_sheet('Empty');book.save(root/'native.xlsx')
"#;
    assert!(std::process::Command::new(python())
        .args(["-I", "-B", "-c", script])
        .arg(dir)
        .env_clear()
        .current_dir(std::env::temp_dir())
        .status()
        .unwrap()
        .success());
}
#[tokio::test]
async fn real_native_office_uses_optional_converter_without_pdf_models() {
    if std::env::var_os("COURSE_TEST_PYTHON").is_none() {
        eprintln!("optional native Office test requires COURSE_TEST_PYTHON advanced environment");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    generate_office(dir.path());
    let r = open(&dir.path().join("courses.db"));
    let importer = CourseSources::with_docling(r.clone(), worker(bootstrap()), None);
    for (extension, kind, sentinel) in [
        ("docx", SourceKind::Docx, "DOCX_SENTINEL"),
        ("pptx", SourceKind::Pptx, "PPTX_SENTINEL"),
        ("xlsx", SourceKind::Xlsx, "XLSX_SENTINEL"),
    ] {
        let id = course(&r);
        let path = dir.path().join(format!("native.{extension}"));
        let source = importer
            .import_file(
                &id,
                "Native Office",
                kind.clone(),
                &path,
                DEADLINE,
                ProbeCancellation::new(),
            )
            .await
            .unwrap();
        assert_eq!(source.metadata.extractor_version, DOCLING_EXTRACTOR_VERSION);
        let rows = r.store.get_source_sections(&source.id).unwrap();
        assert!(rows.iter().any(|r| r.text.contains(sentinel)));
        match kind {
            SourceKind::Docx => {
                assert!(rows.iter().any(
                    |r| matches!(&r.locator,Locator::Document{heading:Some(h),..}if h=="Routing")
                ));
                assert!(rows
                    .iter()
                    .any(|r| r.text.contains("Gi1") && r.text.contains('|')));
            }
            SourceKind::Pptx => {
                assert!(rows.iter().any(|r| r.locator == Locator::Slide { slide: 2 }
                    && r.status == SectionStatus::NoText))
            }
            SourceKind::Xlsx => {
                assert!(source
                    .metadata
                    .warnings
                    .contains(&SourceWarning::SpreadsheetFormulasNotEvaluated));
                assert_eq!(source.quality, SourceQuality::Partial);
                assert!(rows.iter().any(|r| r.locator
                    == Locator::Sheet {
                        index: 2,
                        name: "Empty".into()
                    }));
            }
            _ => unreachable!(),
        }
    }
    let id = course(&r);
    let basic = CourseSources::new(r.clone(), worker(bootstrap()));
    let error = basic
        .import_file(
            &id,
            "Needs advanced",
            SourceKind::Docx,
            &dir.path().join("native.docx"),
            DEADLINE,
            ProbeCancellation::new(),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("optional advanced"));
    assert_eq!(r.store.get(&id).unwrap().revision, 1);
}
#[tokio::test]
async fn real_pdf_ocr_uses_verified_offline_models_and_never_falls_back() {
    let Some(model_dir) = std::env::var_os("COURSE_TEST_DOCLING_MODEL_DIR").map(PathBuf::from)
    else {
        eprintln!("optional real OCR test requires COURSE_TEST_DOCLING_MODEL_DIR");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scan.pdf");
    let script="import sys;from PIL import Image,ImageDraw,ImageFont;im=Image.new('RGB',(1600,1000),'white');ImageDraw.Draw(im).text((50,100),'OCR SENTINEL 731 OSPF uses link state routing.',font=ImageFont.load_default(size=44),fill='black');im.save(sys.argv[1],format='PDF')";
    assert!(std::process::Command::new(python())
        .args(["-I", "-B", "-c", script])
        .arg(&path)
        .env_clear()
        .current_dir(std::env::temp_dir())
        .status()
        .unwrap()
        .success());
    let r = open(&dir.path().join("courses.db"));
    let id = course(&r);
    let missing = CourseSources::with_docling(r.clone(), worker(bootstrap()), None);
    let error = missing
        .import_file(
            &id,
            "Missing models",
            SourceKind::Pdf,
            &path,
            DEADLINE,
            ProbeCancellation::new(),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("verified local Docling"));
    assert_eq!(r.store.get(&id).unwrap().revision, 1);
    let importer = CourseSources::with_docling(r.clone(), worker(bootstrap()), Some(model_dir));
    let source = importer
        .import_file(
            &id,
            "Real OCR",
            SourceKind::Pdf,
            &path,
            DEADLINE,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    let rows = r.store.get_source_sections(&source.id).unwrap();
    let text = rows.iter().map(|r| r.text.as_str()).collect::<String>();
    assert!(
        text.contains("SENTINEL") && text.contains("731"),
        "OCR sentinel not recovered"
    );
    assert!(rows.iter().any(|r| r.locator == Locator::Pdf { page: 1 }));
    assert_eq!(source.metadata.extractor_version, DOCLING_EXTRACTOR_VERSION);
}

#[tokio::test]
async fn advanced_error_frames_use_engine_neutral_fixed_messages() {
    let dir = tempfile::tempdir().unwrap();
    let r = open(&dir.path().join("courses.db"));
    let path = dir.path().join("input.pdf");
    std::fs::write(&path, "error-frame fixture, not OCR input").unwrap();
    for (code, message) in [
        (
            "empty",
            "No extractable text: import a clearer supported document",
        ),
        (
            "limit",
            "Document exceeds extraction limits: import a smaller document",
        ),
    ] {
        let id = course(&r);
        let script=format!("import sys,json\nr=json.loads(sys.stdin.readline())\nassert r['operation']=='extract_docling'\nprint(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],type='error',error=dict(code='{code}',message='UNTRUSTED_WORKER_DIAGNOSTIC'))))");
        let importer = CourseSources::with_docling(r.clone(), worker(script), None);
        let error = importer
            .import_file(
                &id,
                "Error fixture",
                SourceKind::Pdf,
                &path,
                DEADLINE,
                ProbeCancellation::new(),
            )
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(error, format!("{message} (extract_{code})"));
        assert!(!error.contains("UNTRUSTED_WORKER_DIAGNOSTIC"));
        assert!(r.store.list_sources(&id).unwrap().is_empty());
    }
}
