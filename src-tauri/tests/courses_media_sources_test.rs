use ccie_terminal_lib::courses::store::*;
use parking_lot::Mutex;
use serde_json::json;
use std::sync::Arc;

fn draft(kind: &str) -> SourceDraft {
    serde_json::from_value(json!({
        "title":"BGP recording", "kind":kind,
        "origin":{"kind":"local","display_name":"recording.media"},
        "sha256":"a".repeat(64), "bytes":123, "extractor_version":"transcript-1"
    }))
    .expect("public source DTO must accept media")
}
fn sections(ranges: &[(u64, u64)]) -> Vec<SourceSection> {
    ranges
        .iter()
        .enumerate()
        .map(|(ordinal, (start, end))| {
            serde_json::from_value(json!({
                "ordinal":ordinal,"locator":{"kind":"time","start_ms":start,"end_ms":end},
                "status":"ready","text":"BGP evidence"
            }))
            .unwrap()
        })
        .collect()
}
fn intake() -> Intake {
    Intake {
        baseline: "routing".into(),
        goals: "BGP".into(),
        study_minutes: 60,
        mode: CoverageMode::Concise,
        generate_videos: false,
    }
}
fn open(path: &std::path::Path) -> CourseStore {
    CourseStore::new(Arc::new(Mutex::new(
        ccie_terminal_lib::db::open_and_migrate(path).unwrap(),
    )))
}
#[test]
fn invalid_media_ranges_order_and_kind_leave_revision_and_sources_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("courses.db"));
    let course = store.create("media", intake()).unwrap();
    for kind in ["audio", "video"] {
        for ranges in [vec![(0, 0)], vec![(3, 2)], vec![(5, 10), (4, 20)]] {
            assert!(store
                .attach_source(&course.id, 1, draft(kind), sections(&ranges))
                .is_err());
        }
        for locator in [
            json!({"kind":"lines","start":1,"end":2}),
            json!({"kind":"pdf","page":1}),
        ] {
            let mut rows = sections(&[(0, 1)]);
            rows[0].locator = serde_json::from_value(locator).unwrap();
            assert!(store
                .attach_source(&course.id, 1, draft(kind), rows)
                .is_err());
        }
    }
    for kind in ["pdf", "txt", "md", "html", "docx", "pptx", "xlsx"] {
        assert!(store
            .attach_source(&course.id, 1, draft(kind), sections(&[(0, 1)]))
            .is_err());
    }
    assert_eq!(store.get(&course.id).unwrap().revision, 1);
    assert!(store.list_sources(&course.id).unwrap().is_empty());
    for locator in [
        json!({"kind":"time","start_ms":-1,"end_ms":2}),
        json!({"kind":"time","start_ms":0.5,"end_ms":2}),
        json!({"kind":"time","start_ms":0,"end_ms":-1}),
        json!({"kind":"time","start_ms":0,"end_ms":2.5}),
        json!({"kind":"time","start_ms":0,"end_ms":2,"duration_ms":3}),
    ] {
        assert!(serde_json::from_value::<Locator>(locator).is_err());
    }
}
#[test]
fn machine_transcript_is_partial_without_changing_empty_warning_serialization() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("courses.db"));
    let course = store.create("transcript", intake()).unwrap();
    let mut metadata = draft("audio");
    assert!(serde_json::to_value(&metadata)
        .unwrap()
        .get("warnings")
        .is_none());
    metadata.warnings = serde_json::from_value(json!(["machine_transcript"])).unwrap();
    let record = store
        .attach_source(&course.id, 1, metadata.clone(), sections(&[(0, 1)]))
        .unwrap();
    assert_eq!(record.quality, SourceQuality::Partial);
    assert_eq!(store.get_source(&record.id).unwrap().metadata, metadata);
    assert_eq!(
        serde_json::to_value(&record.metadata).unwrap()["warnings"],
        json!(["machine_transcript"])
    );
}
#[test]
fn timestamped_media_evidence_round_trips_and_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("courses.db");
    for kind in ["audio", "video"] {
        let store = open(&path);
        let course = store.create(kind, intake()).unwrap();
        // Zero, repeated anchors, overlaps and decreasing ends are valid; only starts order.
        let rows = sections(&[(0, 5000), (0, 5000), (1000, 2000), (6000, u64::MAX)]);
        let metadata = draft(kind);
        let record = store
            .attach_source(&course.id, 1, metadata.clone(), rows.clone())
            .unwrap();
        assert_eq!(record.quality, SourceQuality::Ready);
        assert_eq!(record.sections, 4);
        assert_eq!(store.get(&course.id).unwrap().revision, 2);
        assert_eq!(
            store
                .attach_source(&course.id, 2, metadata.clone(), rows.clone())
                .unwrap(),
            record
        );
        assert_eq!(store.get(&course.id).unwrap().revision, 2);
        let evidence = record.evidence_id(1);
        assert_eq!(evidence, format!("{}:1", record.id));
        assert_ne!(record.evidence_id(0), evidence);
        drop(store);
        let store = open(&path);
        assert_eq!(
            store.list_sources(&course.id).unwrap(),
            vec![record.clone()]
        );
        assert_eq!(store.get_source(&record.id).unwrap(), record);
        assert_eq!(store.get_source_sections(&record.id).unwrap(), rows);
        assert_eq!(
            serde_json::to_value(&rows[2].locator).unwrap(),
            json!({"kind":"time","start_ms":1000,"end_ms":2000})
        );
        assert_eq!(
            store.get_source(&record.id).unwrap().evidence_id(1),
            evidence
        );
    }
}
