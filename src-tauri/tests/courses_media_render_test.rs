use ccie_terminal_lib::courses::{
    artifacts::ArtifactStore,
    engine::{ArtifactRef, MediaOutput},
    media::{required_roles, validate_mp4, validate_output},
};
use sha2::{Digest, Sha256};
use std::io::Write;
fn publish(store: &ArtifactStore, bytes: &[u8]) -> ArtifactRef {
    let mut f = tempfile::tempfile().unwrap();
    f.write_all(bytes).unwrap();
    let a = store
        .publish(f, bytes.len() as u64, &hex::encode(Sha256::digest(bytes)))
        .unwrap();
    ArtifactRef {
        sha256: a.sha256,
        bytes: a.bytes,
    }
}
#[test]
fn off_requires_no_outputs() {
    assert!(required_roles(false).is_empty());
    assert_eq!(required_roles(true), ["video", "captions", "transcript"]);
}
#[test]
fn selected_media_needs_explicit_opt_in_rationale_and_bounded_duration() {
    use ccie_terminal_lib::courses::{engine::Syllabus, media::validate_selection, store::Intake};
    let price = serde_json::json!({"currency":null,"estimated_micros":null,"maximum_micros":null,"basis":"Not configured","known":false});
    let mut syllabus: Syllabus = serde_json::from_value(serde_json::json!({"schema_version":1,"title":"Course","source_fingerprint":"a".repeat(64),"analysis_manifest":{"sha256":"a".repeat(64),"bytes":1},"coverage":{"sha256":"b".repeat(64),"bytes":1},"lessons":[{"id":"intro","title":"Introduction","objectives":["Explain"],"prerequisites":[],"study_minutes":5,"evidence_ids":["source:0"],"video":{"selected":false,"rationale":null,"estimated_seconds":null,"estimate":price}}],"exclusions":[],"conflicts":[],"provider":{"provider":"fixture","model":"fixture","destination":"https://example.invalid","config_fingerprint":"a".repeat(64)},"production_estimate":price,"prompt_version":"fixture"})).unwrap();
    let mut intake: Intake = serde_json::from_value(serde_json::json!({"baseline":"None","goals":"Learn","study_minutes":10,"mode":"concise","generate_videos":false})).unwrap();
    validate_selection(&intake, &syllabus).unwrap();
    syllabus.lessons[0].video.selected = true;
    assert!(validate_selection(&intake, &syllabus).is_err());
    intake.generate_videos = true;
    assert!(validate_selection(&intake, &syllabus).is_err());
    syllabus.lessons[0].video.rationale = Some("Show the process".into());
    syllabus.lessons[0].video.estimated_seconds = Some(60);
    validate_selection(&intake, &syllabus).unwrap();
    syllabus.lessons[0].video.estimated_seconds = Some(601);
    assert!(validate_selection(&intake, &syllabus).is_err());
    syllabus.lessons[0].video.selected = false;
    validate_selection(&intake, &syllabus).unwrap();
}
#[test]
fn reject_fake_truncated_or_external_data_as_mp4() {
    for bytes in [
        &b"fake MP4"[..],
        &b"\0\0\0\x10ftypisom"[..],
        &b"\0\0\0\x01moov\xff\xff\xff\xff\xff\xff\xff\xff"[..],
    ] {
        assert!(validate_mp4(bytes, 1000, 1280, 720).is_err());
    }
}
#[test]
#[ignore = "Explicit retained authorized Phase0 fixture; no new media tool calls"]
fn reject_bad_caption_timing_even_with_valid_video() {
    let path = std::env::var("COURSE_RETAINED_MP4").expect("retained fixture path");
    let bytes = std::fs::read(path).unwrap();
    validate_mp4(&bytes, 10450, 1280, 720).unwrap();
    let root = tempfile::tempdir().unwrap();
    let assets = ArtifactStore::new(root.path()).unwrap();
    let out = MediaOutput {
        schema_version: 1,
        lesson_id: "intro".into(),
        video: publish(&assets, &bytes),
        captions: publish(
            &assets,
            b"WEBVTT\n\n1\n00:00:20.000 --> 00:00:01.000\ninvalid\n",
        ),
        transcript: publish(&assets, b"Actual retained synthetic narration"),
        duration_ms: 10450,
        width: 1280,
        height: 720,
        voice: "Samantha".into(),
        renderer_version: "macos-say-fixed-slides-v1".into(),
        citations: vec![],
    };
    assert!(
        validate_output(&assets, &out).is_err(),
        "reversed out-of-range captions cannot pass validation"
    );
}
#[test]
#[ignore = "Explicit retained authorized Phase0 fixture; no new media tool calls"]
fn actual_retained_h264_aac_envelope() {
    let bytes = std::fs::read(std::env::var("COURSE_RETAINED_MP4").expect("retained fixture path"))
        .unwrap();
    validate_mp4(&bytes, 10450, 1280, 720).unwrap();
    assert!(validate_mp4(&bytes, 2000, 1280, 720).is_err());
    let mut altered = bytes.clone();
    let positions: Vec<_> = bytes
        .windows(4)
        .enumerate()
        .filter(|(_, s)| *s == b"avc1")
        .map(|(i, _)| i)
        .collect();
    let index = *positions.last().unwrap();
    altered[index..index + 4].copy_from_slice(b"hev1");
    assert!(validate_mp4(&altered, 10450, 1280, 720).is_err());
    let index = bytes
        .windows(8)
        .position(|s| s == b"url \0\0\0\x01")
        .unwrap();
    let mut external = bytes;
    external[index + 7] = 0;
    assert!(validate_mp4(&external, 10450, 1280, 720).is_err());
}
