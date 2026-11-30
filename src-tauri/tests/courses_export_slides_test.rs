// Reuse the existing bounded artifact fixture without changing its tests.
include!("courses_export_complete_test.rs");
use base64::Engine;
use ccie_terminal_lib::courses::export::{export_course_with_presentation, ExportPresentation};

#[test]
fn presentation_modes_preserve_reading_markdown_and_hash_every_file() {
    let root = tempfile::tempdir().unwrap();
    let assets = ArtifactStore::new(root.path().join("assets")).unwrap();
    let (output, lessons, evidence) = fixture(&assets);
    let parent = root.path().canonicalize().unwrap();
    let mut original_md = None;
    for (i, mode) in [
        ExportPresentation::Pages,
        ExportPresentation::Slides,
        ExportPresentation::Both,
    ]
    .into_iter()
    .enumerate()
    {
        let destination = parent.join(format!("mode-{i}"));
        export_course_with_presentation(
            &assets,
            &output,
            &lessons,
            &[],
            &evidence,
            &[],
            &destination,
            false,
            false,
            mode,
        )
        .unwrap();
        let md = std::fs::read(destination.join("lesson-001.md")).unwrap();
        if let Some(original) = &original_md {
            assert_eq!(&md, original);
        } else {
            original_md = Some(md);
        }
        let reading = std::fs::read_to_string(destination.join("lesson-001.html")).unwrap();
        let index = std::fs::read_to_string(destination.join("index.html")).unwrap();
        assert!(index.contains("lesson-001.html"));
        if mode != ExportPresentation::Pages {
            assert!(index.contains("lesson-001.slides.html"));
            assert!(reading.contains("lesson-001.slides.html"));
            let deck = std::fs::read_to_string(destination.join("lesson-001.slides.html")).unwrap();
            for text in [
                "Explain",
                "First",
                "Then",
                "Hypothetical illustration",
                "Result",
                "A misconception",
                "Review factual accuracy",
                "bounded exact excerpt",
                "source.pdf",
                "Historical saved lesson validation",
                "not independently reviewed",
                "lesson-001.html",
            ] {
                assert!(deck.contains(text), "Missing {text}");
            }
            assert!(deck.contains("&lt;script&gt;"));
            assert!(!deck.contains("<script>alert"));
            assert!(!deck.contains("href=\"javascript:"));
            assert!(!deck.contains("<img"));
            assert!(deck.contains("<details class=\"course-sources\">"));
            assert!(!deck.contains("<dialog open"));
            assert!(deck.contains("connect-src 'none'"));
            let script = deck
                .split_once("<script>")
                .unwrap()
                .1
                .split_once("</script>")
                .unwrap()
                .0;
            let hash =
                base64::engine::general_purpose::STANDARD.encode(Sha256::digest(script.as_bytes()));
            assert!(deck.contains(&format!("script-src 'sha256-{hash}'")));
        } else {
            assert!(!destination.join("lesson-001.slides.html").exists());
        }
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(destination.join("manifest.json")).unwrap())
                .unwrap();
        for file in manifest["files"].as_array().unwrap() {
            let data = std::fs::read(destination.join(file["name"].as_str().unwrap())).unwrap();
            assert_eq!(hex::encode(Sha256::digest(&data)), file["sha256"]);
            assert_eq!(data.len() as u64, file["bytes"].as_u64().unwrap());
        }
        assert!(export_course_with_presentation(
            &assets,
            &output,
            &lessons,
            &[],
            &evidence,
            &[],
            &destination,
            false,
            false,
            mode
        )
        .is_err());
    }
    assert!(serde_json::from_str::<ExportPresentation>("\"unknown\"").is_err());
    assert_eq!(ExportPresentation::default(), ExportPresentation::Pages);
}

#[test]
fn slides_do_not_bypass_review_or_owned_content_checks() {
    let root = tempfile::tempdir().unwrap();
    let assets = ArtifactStore::new(root.path().join("assets")).unwrap();
    let (output, lessons, evidence) = fixture(&assets);
    let mut incomplete = output.clone();
    incomplete.validation.state = ValidationState::NeedsReview;
    let destination = root.path().canonicalize().unwrap().join("draft");
    assert!(export_course_with_presentation(
        &assets,
        &incomplete,
        &lessons,
        &[],
        &evidence,
        &[],
        &destination,
        false,
        false,
        ExportPresentation::Both
    )
    .is_err());
    export_course_with_presentation(
        &assets,
        &incomplete,
        &lessons,
        &[],
        &evidence,
        &[],
        &destination,
        false,
        true,
        ExportPresentation::Both,
    )
    .unwrap();
    assert!(std::fs::read_to_string(destination.join("index.html"))
        .unwrap()
        .contains("INCOMPLETE EXPORT"));
    let mut changed = lessons.clone();
    changed[0].explanation_markdown.push_str("tampered");
    assert!(export_course_with_presentation(
        &assets,
        &output,
        &changed,
        &[],
        &evidence,
        &[],
        &destination,
        true,
        true,
        ExportPresentation::Slides
    )
    .is_err());
}
