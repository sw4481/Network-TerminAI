use ccie_terminal_lib::courses::store::*;
use parking_lot::Mutex;
use serde_json::json;
use std::sync::Arc;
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
fn draft() -> SourceDraft {
    SourceDraft {
        title: "BGP notes".into(),
        kind: SourceKind::Pdf,
        origin: SourceOrigin::Local {
            display_name: "notes.pdf".into(),
        },
        sha256: "a".repeat(64),
        bytes: 123,
        extractor_version: "pdf-1".into(),
        warnings: Vec::new(),
    }
}
fn sections() -> Vec<SourceSection> {
    vec![
        SourceSection {
            ordinal: 0,
            locator: Locator::Pdf { page: 1 },
            status: SectionStatus::Ready,
            text: "BGP evidence".into(),
        },
        SourceSection {
            ordinal: 1,
            locator: Locator::Pdf { page: 2 },
            status: SectionStatus::NoText,
            text: String::new(),
        },
    ]
}
#[test]
fn immutable_attachment_dedup_stale_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("courses.db");
    let s = open(&path);
    let c = s.create("BGP", intake()).unwrap();
    assert!(s.attach_source("missing", 1, draft(), sections()).is_err());
    let a = s
        .attach_source(&c.id, c.revision, draft(), sections())
        .unwrap();
    assert_eq!(a.quality, SourceQuality::Partial);
    assert_eq!(a.sections, 2);
    let rev = s.get(&c.id).unwrap().revision;
    assert_eq!(rev, 2);
    assert!(s.attach_source(&c.id, 1, draft(), sections()).is_err());
    assert_eq!(
        s.attach_source(&c.id, rev, draft(), sections()).unwrap().id,
        a.id
    );
    assert_eq!(s.get(&c.id).unwrap().revision, rev);
    let citation = a.evidence_id(0);
    drop(s);
    let s = open(&path);
    assert_eq!(s.get_source(&a.id).unwrap().evidence_id(0), citation);
    assert_eq!(s.get_source_sections(&a.id).unwrap(), sections());
    assert_eq!(s.list_sources(&c.id).unwrap()[0].id, a.id);
    assert!(s.list_sources("missing").is_err());
    assert!(s.get_source("missing").is_err());
    assert!(s.get_source_sections("missing").is_err());
}
#[test]
fn source_change_invalidates_plan_and_carries_links_across_plan_and_budget() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(&dir.path().join("db"));
    let c = s.create("BGP", intake()).unwrap();
    let a = s.attach_source(&c.id, 1, draft(), sections()).unwrap();
    s.save_plan(&c.id, intake(), json!({"lesson":"a"})).unwrap();
    let old = s
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 1,
            },
        )
        .unwrap();
    let amended = s
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 2,
            },
        )
        .unwrap();
    assert!(amended.revision > old.revision);
    assert_eq!(s.list_sources(&c.id).unwrap()[0].id, a.id);
    let mut d = draft();
    d.sha256 = "b".repeat(64);
    let b = s
        .attach_source(&c.id, amended.revision, d, sections())
        .unwrap();
    let current = s.get(&c.id).unwrap();
    assert!(current.plan.is_none());
    assert!(current.fingerprint.is_empty());
    assert!(current.active_approval_id.is_none());
    assert_eq!(s.list_sources(&c.id).unwrap().len(), 2);
    assert_ne!(a.id, b.id);
    assert_eq!(s.approval(&old.id).unwrap().plan, json!({"lesson":"a"}));
    s.save_plan(&c.id, intake(), json!({"lesson":"a"})).unwrap();
    assert_eq!(s.list_sources(&c.id).unwrap().len(), 2);
}
#[test]
fn validates_bounds_locators_and_private_origins_without_mutation() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(&dir.path().join("db"));
    let c = s.create("BGP", intake()).unwrap();
    let mut invalid = vec![];
    let mut v = sections();
    v[0].ordinal = 1;
    invalid.push(v);
    let mut v = sections();
    v[0].locator = Locator::Pdf { page: 0 };
    invalid.push(v);
    let mut v = sections();
    v[0].text = " ".into();
    invalid.push(v);
    let mut v = sections();
    v[1].text = "hidden".into();
    invalid.push(v);
    let mut v = sections();
    v[0].text = "x".repeat(32769);
    invalid.push(v);
    invalid.push(vec![]);
    let mut v = sections();
    v[0].locator = Locator::Lines { start: 1, end: 2 };
    invalid.push(v);
    invalid.push(vec![SourceSection {
        ordinal: 0,
        locator: Locator::Pdf { page: 1 },
        status: SectionStatus::NoText,
        text: String::new(),
    }]);
    for v in invalid {
        assert!(s.attach_source(&c.id, 1, draft(), v).is_err());
    }
    for name in ["/private/notes.pdf", "../notes.pdf", "C:\\notes.pdf"] {
        let mut d = draft();
        d.origin = SourceOrigin::Local {
            display_name: name.into(),
        };
        assert!(s.attach_source(&c.id, 1, d, sections()).is_err());
    }
    for url in [
        "https://user:pass@example.com/",
        "https://example.com/?secret=x",
        "file:///private/notes.pdf",
        "https://example.com/#secret",
    ] {
        let mut d = draft();
        d.origin = SourceOrigin::Web {
            display_url: url.into(),
            origin_hash: "b".repeat(64),
            query_omitted: true,
            fetched_at: "2026-11-16T00:00:00Z".into(),
        };
        assert!(s.attach_source(&c.id, 1, d, sections()).is_err());
    }
    let mut d = draft();
    d.bytes = 256 * 1024 * 1024 + 1;
    assert!(s.attach_source(&c.id, 1, d, sections()).is_err());
    assert_eq!(s.get(&c.id).unwrap().revision, 1);
    assert!(s.list_sources(&c.id).unwrap().is_empty());
}
#[test]
fn repeated_physical_anchors_support_bounded_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(&dir.path().join("db"));
    for (kind, locator) in [
        (SourceKind::Pdf, Locator::Pdf { page: 1 }),
        (
            SourceKind::Html,
            Locator::Html {
                block: 1,
                heading: None,
            },
        ),
        (SourceKind::Txt, Locator::Lines { start: 1, end: 1 }),
        (SourceKind::Md, Locator::Lines { start: 1, end: 3 }),
    ] {
        let c = s.create("chunked", intake()).unwrap();
        let mut d = draft();
        d.kind = kind;
        let chunks: Vec<_> = (0..2)
            .map(|ordinal| SourceSection {
                ordinal,
                locator: locator.clone(),
                status: SectionStatus::Ready,
                text: "x".repeat(32768),
            })
            .collect();
        let record = s.attach_source(&c.id, 1, d, chunks.clone()).unwrap();
        assert_eq!(record.quality, SourceQuality::Ready);
        assert_eq!(s.get_source_sections(&record.id).unwrap(), chunks);
        assert_ne!(record.evidence_id(0), record.evidence_id(1));
    }
    let c = s.create("shared boundary", intake()).unwrap();
    let mut d = draft();
    d.kind = SourceKind::Txt;
    let chunks = vec![
        SourceSection {
            ordinal: 0,
            locator: Locator::Lines { start: 1, end: 3 },
            status: SectionStatus::Ready,
            text: "first".into(),
        },
        SourceSection {
            ordinal: 1,
            locator: Locator::Lines { start: 3, end: 5 },
            status: SectionStatus::Ready,
            text: "second".into(),
        },
    ];
    s.attach_source(&c.id, 1, d.clone(), chunks.clone())
        .unwrap();
    let mut backwards = chunks;
    backwards[1].locator = Locator::Lines { start: 1, end: 2 };
    assert!(s.attach_source(&c.id, 2, d, backwards).is_err());
}
#[test]
fn immutable_metadata_identity_preserves_titles_and_fetch_provenance() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(&dir.path().join("db"));
    let first = s.create("first", intake()).unwrap();
    let second = s.create("second", intake()).unwrap();
    let a = s.attach_source(&first.id, 1, draft(), sections()).unwrap();
    let mut renamed = draft();
    renamed.title = "Independent title".into();
    let b = s
        .attach_source(&second.id, 1, renamed.clone(), sections())
        .unwrap();
    assert_ne!(a.id, b.id);
    assert_eq!(b.metadata, renamed);
    assert_eq!(s.get_source(&a.id).unwrap().metadata, draft());
    assert_eq!(
        s.attach_source(&second.id, 2, renamed, sections())
            .unwrap()
            .id,
        b.id
    );
    let mut web = draft();
    web.origin = SourceOrigin::Web {
        display_url: "https://example.com/notes".into(),
        origin_hash: "b".repeat(64),
        query_omitted: false,
        fetched_at: "2026-11-16T00:00:00Z".into(),
    };
    let old = s
        .attach_source(&first.id, 2, web.clone(), sections())
        .unwrap();
    if let SourceOrigin::Web { fetched_at, .. } = &mut web.origin {
        *fetched_at = "2026-11-17T00:00:00Z".into();
    }
    let recent = s
        .attach_source(&first.id, 3, web.clone(), sections())
        .unwrap();
    assert_ne!(old.id, recent.id);
    assert_eq!(recent.metadata, web);
    assert_eq!(
        s.attach_source(&first.id, 4, web, sections()).unwrap().id,
        recent.id
    );
}
#[test]
fn whitespace_chunks_are_ready_but_whitespace_only_sources_reject() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(&dir.path().join("db"));
    for (kind, locator) in [
        (SourceKind::Pdf, Locator::Pdf { page: 1 }),
        (
            SourceKind::Html,
            Locator::Html {
                block: 1,
                heading: None,
            },
        ),
        (SourceKind::Txt, Locator::Lines { start: 1, end: 1 }),
        (SourceKind::Md, Locator::Lines { start: 1, end: 1 }),
    ] {
        let c = s.create("chunked", intake()).unwrap();
        let mut d = draft();
        d.kind = kind;
        let chunks = vec![
            SourceSection {
                ordinal: 0,
                locator: locator.clone(),
                status: SectionStatus::Ready,
                text: "x".repeat(32768),
            },
            SourceSection {
                ordinal: 1,
                locator,
                status: SectionStatus::Ready,
                text: "\n\n  ".into(),
            },
        ];
        let record = s
            .attach_source(&c.id, 1, d.clone(), chunks.clone())
            .unwrap();
        assert_eq!(record.quality, SourceQuality::Ready);
        assert_eq!(s.get_source_sections(&record.id).unwrap(), chunks);
        let mut blank = chunks;
        blank[0].text = " ".into();
        assert!(s.attach_source(&c.id, 2, d, blank).is_err());
    }
}
#[test]
fn local_display_basename_can_contain_colon() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(&dir.path().join("db"));
    let c = s.create("IPv6", intake()).unwrap();
    let mut d = draft();
    d.origin = SourceOrigin::Local {
        display_name: "IPv6: A Guide.pdf".into(),
    };
    let record = s.attach_source(&c.id, 1, d.clone(), sections()).unwrap();
    assert_eq!(s.get_source(&record.id).unwrap().metadata.origin, d.origin);
}
#[test]
fn worker_sections_reject_unknown_and_duplicate_fields() {
    let valid = serde_json::to_value(&sections()[0]).unwrap();
    let mut extra = valid.clone();
    extra["instructions"] = json!("execute");
    assert!(serde_json::from_value::<SourceSection>(extra).is_err());
    for locator in [
        json!({"kind":"pdf","page":1,"extra":true}),
        json!({"kind":"lines","start":1,"end":2,"extra":true}),
        json!({"kind":"html","block":1,"heading":null,"extra":true}),
    ] {
        let mut extra = valid.clone();
        extra["locator"] = locator;
        assert!(serde_json::from_value::<SourceSection>(extra).is_err());
    }
    assert!(serde_json::from_str::<SourceSection>(
        r#"{"ordinal":0,"ordinal":1,"locator":{"kind":"pdf","page":1},"status":"ready","text":"x"}"#
    )
    .is_err());
    assert!(serde_json::from_str::<Locator>(r#"{"kind":"pdf","page":1,"page":2}"#).is_err());
}
#[test]
fn http_display_origin_is_valid_without_network_access() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(&dir.path().join("db"));
    let c = s.create("HTTP source", intake()).unwrap();
    let mut d = draft();
    d.origin = SourceOrigin::Web {
        display_url: "http://example.com/notes".into(),
        origin_hash: "c".repeat(64),
        query_omitted: false,
        fetched_at: "2026-11-16T00:00:00Z".into(),
    };
    let record = s.attach_source(&c.id, 1, d.clone(), sections()).unwrap();
    assert_eq!(record.metadata.origin, d.origin);
}
#[test]
fn web_query_identity_and_text_limits() {
    let dir = tempfile::tempdir().unwrap();
    let s = open(&dir.path().join("db"));
    let c = s.create("BGP", intake()).unwrap();
    for hash in ["b", "c"] {
        let mut d = draft();
        d.origin = SourceOrigin::Web {
            display_url: "https://example.com/notes".into(),
            origin_hash: hash.repeat(64),
            query_omitted: true,
            fetched_at: "2026-11-16T00:00:00Z".into(),
        };
        s.attach_source(&c.id, s.get(&c.id).unwrap().revision, d, sections())
            .unwrap();
    }
    assert_eq!(s.list_sources(&c.id).unwrap().len(), 2);
    let mut many = Vec::new();
    for i in 0..513 {
        many.push(SourceSection {
            ordinal: i,
            locator: Locator::Pdf { page: i + 1 },
            status: SectionStatus::Ready,
            text: "x".repeat(32768),
        });
    }
    assert!(s.attach_source(&c.id, 3, draft(), many).is_err());
    let many = (0..10001)
        .map(|i| SourceSection {
            ordinal: i,
            locator: Locator::Pdf { page: i + 1 },
            status: SectionStatus::Ready,
            text: "x".into(),
        })
        .collect();
    assert!(s.attach_source(&c.id, 3, draft(), many).is_err());
}
