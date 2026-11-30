use ccie_terminal_lib::courses::{
    artifacts::ArtifactStore,
    engine::*,
    export::{export_course_with_evidence, ExportCitation},
    store::{Locator, SourceOrigin},
};
use sha2::{Digest, Sha256};
use std::io::Write;

fn fixture(assets: &ArtifactStore) -> (CourseOutput, Vec<Lesson>, Vec<ExportCitation>) {
    let provider = ProviderDisclosure {
        provider: "fixture".into(),
        model: "fixture".into(),
        destination: "https://example.invalid".into(),
        config_fingerprint: "a".repeat(64),
    };
    let citations = vec![Citation {
        evidence_id: "source:0".into(),
        quote: Some("bounded exact excerpt".into()),
    }];
    let lessons = vec![Lesson {
        schema_version: 1,
        id: "intro".into(),
        title: "Introduction <script>".into(),
        objectives: vec!["Explain".into()],
        explanation_markdown:
            "<script>alert('x')</script> [remote](javascript:bad) ![image](file:///private)".into(),
        worked_examples: vec![WorkedExample {
            title: "Example".into(),
            hypothetical: true,
            steps: vec!["First".into(), "Then".into()],
            result: "Result".into(),
            citations: citations.clone(),
        }],
        misconceptions: vec!["A misconception".into()],
        diagrams: vec![],
        citations,
        conflicts: vec![],
        limitations: vec!["Review factual accuracy".into()],
        provider,
        prompt_version: "fixture-v1".into(),
    }];
    let bytes = serde_json::to_vec(&lessons[0]).unwrap();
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
            lesson_id: Some("intro".into()),
            artifact: ArtifactRef {
                sha256: artifact.sha256,
                bytes: artifact.bytes,
            },
            mime: "application/json".into(),
        }],
        validation: Validation {
            state: ValidationState::Passed,
            checks: vec![],
            issues: vec![],
        },
        missing_outputs: vec![],
    };
    let evidence = vec![ExportCitation {
        evidence_id: "source:0".into(),
        source_title: "Source title".into(),
        locator: Locator::Pdf { page: 7 },
        origin: SourceOrigin::Local {
            display_name: "source.pdf".into(),
        },
        warnings: vec![],
    }];
    (output, lessons, evidence)
}
#[test]
fn complete_portable_export_has_literal_prose_attribution_navigation_manifest() {
    let root = tempfile::tempdir().unwrap();
    let assets = ArtifactStore::new(root.path().join("assets")).unwrap();
    let (output, lessons, evidence) = fixture(&assets);
    let destination = root.path().canonicalize().unwrap().join("export");
    let result = export_course_with_evidence(
        &assets,
        &output,
        &lessons,
        &[],
        &evidence,
        &destination,
        false,
        false,
    )
    .unwrap();
    assert!(result.missing_outputs.is_empty());
    let html = std::fs::read_to_string(destination.join("lesson-001.html")).unwrap();
    assert!(!html.contains("<script>"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(html.contains("Source title"));
    assert!(html.contains("source.pdf"));
    assert!(html.contains("&quot;page&quot;:7"));
    assert!(html.contains("bounded exact excerpt"));
    let sources_start = html
        .find("<details class=\"course-sources\">")
        .expect("Sources must be collapsed by default");
    let sources = &html[sources_start..];
    let sources_end = sources.find("</details>").unwrap();
    assert!(sources[..sources_end].contains("<summary>Sources and evidence</summary>"));
    assert!(!sources[..sources.find('>').unwrap()].contains(" open"));
    assert!(sources[..sources_end].contains("bounded exact excerpt"));
    assert!(sources[..sources_end].contains("source.pdf"));
    assert!(!html[..sources_start].contains("source.pdf"));
    assert!(html.contains("href=\"index.html\""));
    assert!(html.contains("default-src 'none'"));
    let md = std::fs::read_to_string(destination.join("lesson-001.md")).unwrap();
    assert!(!md.contains("<script>"));
    assert!(md.contains("\\[remote\\]\\("));
    assert!(md.contains("Hypothetical illustration"));
    assert!(md.contains("## Source\n"));
    assert!(md.contains("bounded exact excerpt"));
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(destination.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["originals_included"], false);
    assert_eq!(manifest["incomplete"], false);
    for file in manifest["files"].as_array().unwrap() {
        let data = std::fs::read(destination.join(file["name"].as_str().unwrap())).unwrap();
        assert_eq!(
            hex::encode(Sha256::digest(&data)),
            file["sha256"].as_str().unwrap()
        );
    }
    assert_eq!(std::fs::read_dir(&destination).unwrap().count(), 6);
}
#[test]
fn unresolved_attribution_or_private_paths_reject_before_publication() {
    let root = tempfile::tempdir().unwrap();
    let assets = ArtifactStore::new(root.path().join("assets")).unwrap();
    let (output, lessons, mut evidence) = fixture(&assets);
    let destination = root.path().canonicalize().unwrap().join("export");
    assert!(export_course_with_evidence(
        &assets,
        &output,
        &lessons,
        &[],
        &[],
        &destination,
        false,
        true
    )
    .is_err());
    evidence[0].origin = SourceOrigin::Local {
        display_name: "/private/secret.pdf".into(),
    };
    assert!(export_course_with_evidence(
        &assets,
        &output,
        &lessons,
        &[],
        &evidence,
        &destination,
        false,
        true
    )
    .is_err());
    assert!(!destination.exists());
}
#[test]
fn changed_lesson_or_missing_owned_binding_never_bypasses_with_incomplete() {
    let root = tempfile::tempdir().unwrap();
    let assets = ArtifactStore::new(root.path().join("assets")).unwrap();
    let (mut output, mut lessons, evidence) = fixture(&assets);
    let destination = root.path().canonicalize().unwrap().join("export");
    lessons[0].title = "tampered".into();
    assert!(export_course_with_evidence(
        &assets,
        &output,
        &lessons,
        &[],
        &evidence,
        &destination,
        false,
        true
    )
    .is_err());
    output.assets.clear();
    assert!(export_course_with_evidence(
        &assets,
        &output,
        &lessons,
        &[],
        &evidence,
        &destination,
        false,
        true
    )
    .is_err());
    assert!(!destination.exists());
}
#[test]
fn explicit_incomplete_export_is_visibly_marked() {
    let root = tempfile::tempdir().unwrap();
    let assets = ArtifactStore::new(root.path().join("assets")).unwrap();
    let (mut output, lessons, evidence) = fixture(&assets);
    let destination = root.path().canonicalize().unwrap().join("export");
    output.missing_outputs.push("video:intro".into());
    assert!(export_course_with_evidence(
        &assets,
        &output,
        &lessons,
        &[],
        &evidence,
        &destination,
        false,
        false
    )
    .is_err());
    let result = export_course_with_evidence(
        &assets,
        &output,
        &lessons,
        &[],
        &evidence,
        &destination,
        false,
        true,
    )
    .unwrap();
    assert_eq!(result.missing_outputs, ["video:intro"]);
    assert!(std::fs::read_to_string(destination.join("index.html"))
        .unwrap()
        .contains("INCOMPLETE EXPORT"));
    assert!(std::fs::read_to_string(destination.join("index.md"))
        .unwrap()
        .contains("INCOMPLETE EXPORT"));
}
#[test]
fn overwrite_preserves_all_old_user_bytes_and_rejects_unsafe_destination() {
    let root = tempfile::tempdir().unwrap();
    let assets = ArtifactStore::new(root.path().join("assets")).unwrap();
    let (output, lessons, evidence) = fixture(&assets);
    let parent = root.path().canonicalize().unwrap();
    let destination = parent.join("export");
    export_course_with_evidence(
        &assets,
        &output,
        &lessons,
        &[],
        &evidence,
        &destination,
        false,
        false,
    )
    .unwrap();
    std::fs::write(destination.join("personal.txt"), "keep").unwrap();
    assert!(export_course_with_evidence(
        &assets,
        &output,
        &lessons,
        &[],
        &evidence,
        &destination,
        false,
        false
    )
    .is_err());
    export_course_with_evidence(
        &assets,
        &output,
        &lessons,
        &[],
        &evidence,
        &destination,
        true,
        false,
    )
    .unwrap();
    let backup = std::fs::read_dir(&parent)
        .unwrap()
        .map(Result::unwrap)
        .find(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".course-backup-")
        })
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(backup.path().join("personal.txt")).unwrap(),
        "keep"
    );
    #[cfg(unix)]
    {
        let alias = parent.join("alias");
        std::os::unix::fs::symlink(&destination, &alias).unwrap();
        assert!(export_course_with_evidence(
            &assets,
            &output,
            &lessons,
            &[],
            &evidence,
            &alias,
            true,
            false
        )
        .is_err());
        assert!(export_course_with_evidence(
            &assets,
            &output,
            &lessons,
            &[],
            &evidence,
            &alias.join("child"),
            false,
            false
        )
        .is_err());
    }
}
