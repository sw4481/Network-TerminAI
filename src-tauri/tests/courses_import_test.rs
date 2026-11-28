#![cfg(unix)]
use ccie_terminal_lib::courses::{
    artifacts::Artifact,
    runtime::CourseRuntime,
    sources::CourseSources,
    store::{Budget, CoverageMode, Intake, Locator, SourceKind, SourceOrigin, SourceQuality},
    worker::{ProbeCancellation, WorkerSupervisor},
};
use parking_lot::Mutex;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
const DEADLINE: Duration = Duration::from_secs(10);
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
    }
    Arc::new(CourseRuntime::open(Arc::new(Mutex::new(conn)), path).unwrap())
}
fn course(r: &CourseRuntime) -> String {
    r.store
        .create(
            "Import",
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
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .join("sidecar/.venv/bin/python")
        })
}
fn script(body: String) -> WorkerSupervisor {
    WorkerSupervisor::trusted_script(python(), body).unwrap()
}
fn bootstrap() -> String {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/src");
    format!("import sys,runpy;sys.path.insert(0,{});runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')",serde_json::to_string(&source).unwrap())
}
fn real(r: Arc<CourseRuntime>) -> CourseSources {
    CourseSources::new(r, script(bootstrap()))
}
fn pdf(path: &Path, mode: &str) {
    let code = r#"import sys
from pypdf import PdfWriter
from pypdf.generic import DictionaryObject as D,NameObject as N,DecodedStreamObject as S,NumberObject as I
w=PdfWriter()
for index in range(2):
 p=w.add_blank_page(width=100,height=100);s=S()
 if index==0 and sys.argv[2]!='scan':
  f=D({N('/Type'):N('/Font'),N('/Subtype'):N('/Type1'),N('/BaseFont'):N('/Helvetica')})
  p[N('/Resources')]=D({N('/Font'):D({N('/F1'):w._add_object(f)})});s.set_data(b'BT /F1 12 Tf 10 50 Td (Evidence) Tj ET')
 else:
  image=S();image.set_data(b'\xff\xff\xff');image.update({N('/Type'):N('/XObject'),N('/Subtype'):N('/Image'),N('/Width'):I(1),N('/Height'):I(1),N('/ColorSpace'):N('/DeviceRGB'),N('/BitsPerComponent'):I(8)})
  p[N('/Resources')]=D({N('/XObject'):D({N('/Im0'):w._add_object(image)})});s.set_data(b'q 50 0 0 50 0 0 cm /Im0 Do Q')
 p[N('/Contents')]=w._add_object(s)
if sys.argv[2]=='encrypted':w.encrypt('private')
w.write(sys.argv[1])
"#;
    assert!(std::process::Command::new(python())
        .args(["-I", "-B", "-c", code])
        .arg(path)
        .arg(mode)
        .env_clear()
        .current_dir(std::env::temp_dir())
        .status()
        .unwrap()
        .success());
}
#[tokio::test]
async fn real_text_html_pdf_snapshot_locators_dedup_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("courses.db");
    let runtime = open(&db);
    let id = course(&runtime);
    let importer = real(runtime.clone());
    let text = dir.path().join("notes.txt");
    let contents = format!("first\n{}\nlast\n", "é".repeat(40000));
    std::fs::write(&text, &contents).unwrap();
    let source = importer
        .import_file(
            &id,
            "Notes",
            SourceKind::Txt,
            &text,
            DEADLINE,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        source.metadata.origin,
        SourceOrigin::Local {
            display_name: "notes.txt".into()
        }
    );
    let rows = runtime.store.get_source_sections(&source.id).unwrap();
    assert_eq!(
        rows.iter().map(|s| s.text.as_str()).collect::<String>(),
        contents
    );
    assert!(rows.len() > 2);
    assert_eq!(rows[0].locator, Locator::Lines { start: 1, end: 1 });
    let revision = runtime.store.get(&id).unwrap().revision;
    assert_eq!(
        importer
            .import_file(
                &id,
                "Notes",
                SourceKind::Txt,
                &text,
                DEADLINE,
                ProbeCancellation::new()
            )
            .await
            .unwrap()
            .id,
        source.id
    );
    assert_eq!(runtime.store.get(&id).unwrap().revision, revision);
    std::fs::write(&text, "changed original").unwrap();
    runtime
        .assets
        .verify(&Artifact {
            sha256: source.metadata.sha256.clone(),
            bytes: source.metadata.bytes,
        })
        .unwrap();
    let c = runtime.store.get(&id).unwrap();
    runtime
        .store
        .save_plan(&id, c.intake, serde_json::json!({"plan":1}))
        .unwrap();
    runtime
        .store
        .approve(
            &id,
            Budget {
                currency: "USD".into(),
                limit_micros: 0,
            },
        )
        .unwrap();
    let html = dir.path().join("source.html");
    std::fs::write(
        &html,
        "<h1>Routing</h1><p>OSPF</p><script>do_not_execute()</script>",
    )
    .unwrap();
    let h = importer
        .import_file(
            &id,
            "HTML",
            SourceKind::Html,
            &html,
            DEADLINE,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert!(runtime.store.get(&id).unwrap().plan.is_none());
    assert!(runtime.store.get(&id).unwrap().active_approval_id.is_none());
    assert_eq!(
        runtime.store.get_source_sections(&h.id).unwrap()[0].locator,
        Locator::Html {
            block: 1,
            heading: Some("Routing".into())
        }
    );
    let path = dir.path().join("digital.pdf");
    pdf(&path, "digital");
    let p = importer
        .import_file(
            &id,
            "PDF",
            SourceKind::Pdf,
            &path,
            DEADLINE,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(p.quality, SourceQuality::Partial);
    let pages = runtime.store.get_source_sections(&p.id).unwrap();
    assert_eq!(pages[1].locator, Locator::Pdf { page: 2 });
    drop(importer);
    drop(runtime);
    let reopened = open(&db);
    assert_eq!(reopened.store.list_sources(&id).unwrap().len(), 3);
    assert_eq!(
        reopened.store.get_source_sections(&source.id).unwrap(),
        rows
    );
}
#[tokio::test]
async fn invalid_empty_encrypted_scanned_symlink_and_cancel_attach_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let r = open(&dir.path().join("courses.db"));
    let id = course(&r);
    let importer = real(r.clone());
    let revision = r.store.get(&id).unwrap().revision;
    for (name, kind, data) in [
        ("bad.pdf", SourceKind::Pdf, b"not a PDF".as_slice()),
        ("empty.txt", SourceKind::Txt, b" \n\t"),
        ("binary.txt", SourceKind::Txt, b"a\0b"),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, data).unwrap();
        assert!(importer
            .import_file(
                &id,
                "Invalid",
                kind,
                &path,
                DEADLINE,
                ProbeCancellation::new()
            )
            .await
            .is_err());
    }
    for mode in ["encrypted", "scan"] {
        let path = dir.path().join(format!("{mode}.pdf"));
        pdf(&path, mode);
        assert!(importer
            .import_file(
                &id,
                "PDF",
                SourceKind::Pdf,
                &path,
                DEADLINE,
                ProbeCancellation::new()
            )
            .await
            .is_err());
    }
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, "valid").unwrap();
    let link = dir.path().join("link.txt");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(importer
        .import_file(
            &id,
            "Link",
            SourceKind::Txt,
            &link,
            DEADLINE,
            ProbeCancellation::new()
        )
        .await
        .is_err());
    let cancel = ProbeCancellation::new();
    cancel.cancel();
    assert!(importer
        .import_file(&id, "Cancelled", SourceKind::Txt, &path, DEADLINE, cancel)
        .await
        .is_err());
    assert!(importer
        .import_url(
            &id,
            "Local forbidden",
            "http://127.0.0.1/source.txt?private=redacted",
            DEADLINE,
            ProbeCancellation::new()
        )
        .await
        .is_err());
    assert_eq!(r.store.get(&id).unwrap().revision, revision);
    assert!(r.store.list_sources(&id).unwrap().is_empty());
}
fn malicious(output: &str, report: &str) -> String {
    let output = output.replace("open(r['output_path'],", "target(");
    format!("import sys,json,os\ndef target(mode):\n return os.fdopen(os.dup(int(os.environ['CCIE_COURSE_OUTPUT_FD'])),mode)\nr=json.loads(sys.stdin.readline())\n{output}\nprint(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],type='completed',result={report})))")
}
#[tokio::test]
async fn malformed_rows_report_counts_and_limits_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let r = open(&dir.path().join("courses.db"));
    let id = course(&r);
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, "valid").unwrap();
    let good =
        "dict(ordinal=0,locator=dict(kind='lines',start=1,end=1),status='ready',text='valid')";
    let control = CourseSources::new(
        r.clone(),
        script(malicious(
            &format!("open(r['output_path'],'w').write(json.dumps({good})+'\\n')"),
            "dict(sections=1,text_bytes=5,no_text=0,units=1)",
        )),
    );
    let control_id = course(&r);
    assert!(
        control
            .import_file(
                &control_id,
                "FD control",
                SourceKind::Txt,
                &path,
                DEADLINE,
                ProbeCancellation::new()
            )
            .await
            .is_ok(),
        "trusted fixture must actually write its inherited output descriptor"
    );
    for (output,report) in [
 ("open(r['output_path'],'w').write('not json\\n')".to_owned(),"dict(sections=1,text_bytes=5,no_text=0,units=1)"),
 (format!("open(r['output_path'],'w').write(json.dumps({good})+'\\n')"),"dict(sections=2,text_bytes=5,no_text=0,units=1)"),
 ("open(r['output_path'],'w').write('x'*262144+'\\n')".into(),"dict(sections=1,text_bytes=5,no_text=0,units=1)"),
 ("open(r['output_path'],'r+b').truncate(33554433)".into(),"dict(sections=1,text_bytes=5,no_text=0,units=1)"),
 ("open(r['output_path'],'w').write(json.dumps(dict(ordinal=2,locator=dict(kind='lines',start=1,end=1),status='ready',text='valid'))+'\\n')".into(),"dict(sections=1,text_bytes=5,no_text=0,units=1)"),
 ("open(r['output_path'],'w').write(json.dumps(dict(ordinal=0,locator=dict(kind='lines',start=1,end=1),status='ready',text='x'*32769))+'\\n')".into(),"dict(sections=1,text_bytes=32769,no_text=0,units=1)")]{let importer=CourseSources::new(r.clone(),script(malicious(&output,report)));assert!(importer.import_file(&id,"Malformed",SourceKind::Txt,&path,DEADLINE,ProbeCancellation::new()).await.is_err());}
    let output="open(r['output_path'],'w').write(json.dumps(dict(ordinal=0,locator=dict(kind='pdf',page=1),status='ready',text='valid'))+'\\n')";
    let importer = CourseSources::new(
        r.clone(),
        script(malicious(
            output,
            "dict(sections=1,text_bytes=5,no_text=0,units=2)",
        )),
    );
    assert!(importer
        .import_file(
            &id,
            "Missing PDF page",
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
#[tokio::test]
async fn stale_revision_during_real_worker_wait_and_dropped_import_never_attach() {
    let dir = tempfile::tempdir().unwrap();
    let r = open(&dir.path().join("courses.db"));
    let id = course(&r);
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, "valid").unwrap();
    let marker = dir.path().join("started");
    let delayed = format!(
        "import pathlib,time;pathlib.Path({}).write_text('started');time.sleep(0.5);{}",
        serde_json::to_string(&marker).unwrap(),
        bootstrap()
    );
    let importer = CourseSources::new(r.clone(), script(delayed));
    let mut import = Box::pin(importer.import_file(
        &id,
        "Stale",
        SourceKind::Txt,
        &path,
        DEADLINE,
        ProbeCancellation::new(),
    ));
    tokio::select! {v=&mut import=>panic!("import ended early: {v:?}"),_=async{tokio::time::timeout(DEADLINE,async{while !marker.exists(){tokio::time::sleep(Duration::from_millis(10)).await;}}).await.unwrap();}=>{}}
    let c = r.store.get(&id).unwrap();
    r.store
        .save_plan(&id, c.intake, serde_json::json!({"changed":true}))
        .unwrap();
    assert!(import.await.is_err());
    assert!(r.store.list_sources(&id).unwrap().is_empty());
    std::fs::remove_file(&marker).unwrap();
    let cancel = ProbeCancellation::new();
    let mut cancelled = Box::pin(importer.import_file(
        &id,
        "Cancel active",
        SourceKind::Txt,
        &path,
        DEADLINE,
        cancel.clone(),
    ));
    tokio::select! {v=&mut cancelled=>panic!("import ended early: {v:?}"),_=async{tokio::time::timeout(DEADLINE,async{while !marker.exists(){tokio::time::sleep(Duration::from_millis(10)).await;}}).await.unwrap();}=>{}}
    cancel.cancel();
    assert!(cancelled.await.is_err());
    assert!(r.store.list_sources(&id).unwrap().is_empty());
    std::fs::remove_file(&marker).unwrap();
    let mut import = Box::pin(importer.import_file(
        &id,
        "Drop",
        SourceKind::Txt,
        &path,
        DEADLINE,
        ProbeCancellation::new(),
    ));
    tokio::select! {v=&mut import=>panic!("import ended early: {v:?}"),_=async{tokio::time::timeout(DEADLINE,async{while !marker.exists(){tokio::time::sleep(Duration::from_millis(10)).await;}}).await.unwrap();}=>{}}
    drop(import);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(r.store.list_sources(&id).unwrap().is_empty());
    assert!(importer
        .import_file(
            &id,
            "Deadline",
            SourceKind::Txt,
            &path,
            Duration::from_millis(50),
            ProbeCancellation::new()
        )
        .await
        .is_err());
    assert!(r.store.list_sources(&id).unwrap().is_empty());
}

#[tokio::test]
async fn extraction_errors_are_actionable_and_contain_no_original_path() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = open(&dir.path().join("courses.db"));
    let id = course(&runtime);
    let importer = real(runtime.clone());
    for (mode, expected) in [("encrypted", "Encrypted PDF"), ("scan", "OCR")] {
        let path = dir.path().join(format!("{mode}.pdf"));
        pdf(&path, mode);
        let error = importer
            .import_file(
                &id,
                "PDF",
                SourceKind::Pdf,
                &path,
                DEADLINE,
                ProbeCancellation::new(),
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
        assert!(!format!("{error:#}").contains(path.to_str().unwrap()));
    }
    let path = dir.path().join("empty.txt");
    std::fs::write(&path, " \n\t").unwrap();
    let error = importer
        .import_file(
            &id,
            "Empty",
            SourceKind::Txt,
            &path,
            DEADLINE,
            ProbeCancellation::new(),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("No extractable text"));
    assert!(!format!("{error:#}").contains(path.to_str().unwrap()));
    assert!(runtime.store.list_sources(&id).unwrap().is_empty());
}

#[tokio::test]
async fn long_text_and_markdown_preserve_trailing_whitespace_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = open(&dir.path().join("courses.db"));
    let id = course(&runtime);
    let importer = real(runtime.clone());
    let contents = format!("{}\n\n\t\n", "x".repeat(32768));
    for (extension, kind) in [("txt", SourceKind::Txt), ("md", SourceKind::Md)] {
        let name = format!("IPv6: A Guide.{extension}");
        let path = dir.path().join(&name);
        std::fs::write(&path, &contents).unwrap();
        let source = importer
            .import_file(
                &id,
                "Text and blank lines",
                kind,
                &path,
                DEADLINE,
                ProbeCancellation::new(),
            )
            .await
            .unwrap();
        assert_eq!(
            source.metadata.origin,
            SourceOrigin::Local { display_name: name }
        );
        let sections = runtime.store.get_source_sections(&source.id).unwrap();
        assert!(sections
            .iter()
            .any(|section| !section.text.is_empty() && section.text.trim().is_empty()));
        assert_eq!(
            sections
                .iter()
                .map(|section| section.text.as_str())
                .collect::<String>(),
            contents
        );
    }
    let before = runtime.store.get(&id).unwrap().revision;
    let path = dir.path().join("whitespace.txt");
    std::fs::write(&path, " \n\t\n".repeat(20000)).unwrap();
    assert!(importer
        .import_file(
            &id,
            "Whitespace only",
            SourceKind::Txt,
            &path,
            DEADLINE,
            ProbeCancellation::new()
        )
        .await
        .is_err());
    assert_eq!(runtime.store.get(&id).unwrap().revision, before);
}

#[test]
fn supported_mime_policy_accepts_extensionless_public_documents() {
    use ccie_terminal_lib::courses::sources::detect_source_kind;
    for (mime, url, expected) in [
        (
            "text/html; charset=utf-8",
            "https://docs.example/guide",
            SourceKind::Html,
        ),
        (
            "application/xhtml+xml",
            "https://wiki.example/wiki/Routing",
            SourceKind::Html,
        ),
        (
            "text/html",
            "https://github.com/example/project/blob/main/README.md",
            SourceKind::Html,
        ),
        (
            "text/markdown",
            "https://docs.example/guide",
            SourceKind::Md,
        ),
        (
            "text/plain",
            "https://docs.example/guide.md",
            SourceKind::Md,
        ),
        ("text/plain", "https://docs.example/README", SourceKind::Txt),
    ] {
        assert_eq!(
            detect_source_kind(b"document", Some(mime), url).unwrap(),
            expected
        );
    }
    assert_eq!(
        detect_source_kind(
            b"%PDF-1.7",
            Some("application/octet-stream"),
            "https://docs.example/download"
        )
        .unwrap(),
        SourceKind::Pdf
    );
    for mime in [
        Some("application/pdf"),
        Some("application/octet-stream"),
        Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
        None,
    ] {
        assert!(detect_source_kind(b"not a PDF", mime, "https://docs.example/source.txt").is_err());
    }
}
