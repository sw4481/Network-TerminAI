use ccie_terminal_lib::courses::{
    artifacts::ArtifactStore,
    engine::*,
    export::{export_course_with_presentation, ExportCitation, ExportPresentation},
    store::{Locator, SourceOrigin},
};
use sha2::{Digest, Sha256};
use std::io::Write;

#[test]
fn friendly_sources_are_local_exact_closed_and_do_not_rewrite_saved_content() {
    let root = tempfile::tempdir().unwrap();
    let assets = ArtifactStore::new(root.path().join("assets")).unwrap();
    let id = "12345678-1234-1234-1234-123456789abc:2";
    let second = "12345678-1234-1234-1234-123456789abc:3";
    let unknown = "12345678-1234-1234-1234-123456789abc:9";
    let marker = format!("[{id}]");
    let quote = format!("Retained quote {marker}");
    let lesson = Lesson {
        schema_version: 1, id: "intro".into(), title: "Introduction".into(),
        objectives: vec![format!("Understand {marker}")],
        explanation_markdown: format!("Prose {marker} and [{unknown}].\n\n`{marker}`\n\n```text\n{marker}\n```\n\n> {marker}\n\n{quote}\n\n[remote](javascript:bad) <script>bad()</script>"),
        worked_examples: vec![WorkedExample {title: "Worked example".into(), hypothetical: true, steps: vec![format!("Use [{second}] then {marker}")], result: "Synthetic result".into(), citations: vec![Citation {evidence_id: second.into(), quote: Some("Second source excerpt".into())}, Citation {evidence_id: id.into(), quote: Some(quote.clone())}]}], misconceptions: vec![],
        diagrams: vec![StaticDiagram {title: "Diagram".into(), kind: DiagramKind::Text, body: marker.clone(), citations: vec![]}],
        citations: vec![Citation { evidence_id: id.into(), quote: Some(quote.clone()) }, Citation {evidence_id: id.into(), quote: Some("Another exact excerpt".into())}],
        conflicts: vec!["Real conflict must remain".into()],
        limitations: vec!["Native compiler output is an unverified draft. Review every substantive claim against the retained source; source-reference ambiguity is unresolved unless explicitly reviewed.".into(), "TOC-only grounding remains limited".into()],
        provider: ProviderDisclosure {provider: "fixture".into(), model: "fixture".into(), destination: "https://example.invalid".into(), config_fingerprint: "a".repeat(64)},
        prompt_version: "courses-native-1".into(),
    };
    let bytes = serde_json::to_vec(&lesson).unwrap();
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(&bytes).unwrap();
    let artifact = assets
        .publish(
            file,
            bytes.len() as u64,
            &hex::encode(Sha256::digest(&bytes)),
        )
        .unwrap();
    let output = CourseOutput {
        schema_version: 1,
        course_id: "course".into(),
        revision: 1,
        approval_id: "approval".into(),
        fingerprint: "a".repeat(64),
        assets: vec![OutputAsset {
            role: AssetRole::Lesson,
            lesson_id: Some(lesson.id.clone()),
            artifact: ArtifactRef {
                sha256: artifact.sha256.clone(),
                bytes: artifact.bytes,
            },
            mime: "application/json".into(),
        }],
        validation: Validation {
            state: ValidationState::NeedsReview,
            checks: vec![],
            issues: vec![],
        },
        missing_outputs: vec![],
    };
    let evidence = vec![ExportCitation {
        evidence_id: id.into(),
        source_title: "Retained source".into(),
        locator: Locator::Pdf { page: 7 },
        origin: SourceOrigin::Local {
            display_name: "source.pdf".into(),
        },
        warnings: vec![],
    }];
    let mut evidence = evidence;
    let mut second_source = evidence[0].clone();
    second_source.evidence_id = second.into();
    second_source.source_title = "Second retained source".into();
    second_source.locator = Locator::Pdf { page: 10 };
    evidence.push(second_source);
    // Retained revision attribution is not enough: only this lesson's exact structured
    // citations can bind an authored marker. Never guess by UUID or neighboring ordinal.
    let mut unrelated = evidence[0].clone();
    unrelated.evidence_id = unknown.into();
    unrelated.source_title = "Unrelated revision evidence".into();
    evidence.push(unrelated);
    let destination = root.path().canonicalize().unwrap().join("export");
    export_course_with_presentation(
        &assets,
        &output,
        std::slice::from_ref(&lesson),
        &[],
        &evidence,
        &[],
        &destination,
        false,
        true,
        ExportPresentation::Both,
    )
    .unwrap();
    let html = std::fs::read_to_string(destination.join("lesson-001.html")).unwrap();
    assert!(html.contains("href=\"#source-1\">Source 1</a>"));
    assert!(html.contains("Unresolved source"));
    assert!(!html.contains(unknown));
    assert!(html.contains(&format!("`{marker}`")));
    assert!(html.contains(&format!("```text\n{marker}\n```")));
    assert!(html.contains(&format!("&gt; {marker}")));
    assert!(html.contains(&format!("<h2>Diagram</h2><pre>{marker}</pre>")));
    assert!(html.contains(&quote));
    assert!(html.contains("Another exact excerpt"));
    assert!(html.contains(
        "Use <a href=\"#source-2\">Source 2</a> then <a href=\"#source-1\">Source 1</a>"
    ));
    let source_one = &html[html.find("<details id=\"source-1\"").unwrap()
        ..html.find("<details id=\"source-2\"").unwrap()];
    assert!(source_one.contains(&quote));
    assert!(source_one.contains("Another exact excerpt"));
    assert!(!source_one.contains("Second source excerpt"));
    assert!(html.contains("Second source excerpt"));
    assert!(!html.contains("Unrelated revision evidence"));
    assert_eq!(html.matches("id=\"source-1\"").count(), 1);
    assert!(html.contains("<details id=\"source-1\"><summary>Source 1"));
    assert!(!html.contains("<details open"));
    assert!(html.contains("navigation excerpts"));
    assert!(!html.contains("Native compiler output is an unverified draft."));
    assert!(html.contains("TOC-only grounding remains limited"));
    assert!(html.contains("Real conflict must remain"));
    assert!(!html.contains("href=\"javascript:"));
    assert!(!html.contains("<script>"));
    let md = std::fs::read_to_string(destination.join("lesson-001.md")).unwrap();
    assert!(md.contains("[Source 1](lesson-001.html#source-1)"));
    assert!(md.contains("Unresolved source"));
    let slides = std::fs::read_to_string(destination.join("lesson-001.slides.html")).unwrap();
    assert!(slides.contains("href=\"lesson-001.html#source-1\">Source 1</a>"));
    assert!(slides.contains("Unresolved source"));
    assert!(!slides.contains(unknown));
    assert!(!slides.contains("href=\"javascript:"));
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(destination.join("manifest.json")).unwrap()).unwrap();
    for entry in manifest["files"].as_array().unwrap() {
        let data = std::fs::read(destination.join(entry["name"].as_str().unwrap())).unwrap();
        assert_eq!(entry["bytes"].as_u64().unwrap(), data.len() as u64);
        assert_eq!(
            entry["sha256"].as_str().unwrap(),
            hex::encode(Sha256::digest(data))
        );
    }
    assert_eq!(serde_json::to_vec(&lesson).unwrap(), bytes);
    assets.verify(&artifact).unwrap();
}
