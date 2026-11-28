#![cfg(unix)]
//! Deterministic analysis fixture, real artifacts/SQLite/reopen. Not model-quality proof.
use ccie_terminal_lib::courses::{engine::*, runtime::CourseRuntime, store::*};
use parking_lot::Mutex;
use std::sync::Arc;
fn runtime(path: &std::path::Path) -> CourseRuntime {
    CourseRuntime::open(
        Arc::new(Mutex::new(
            ccie_terminal_lib::db::open_and_migrate(path).unwrap(),
        )),
        path,
    )
    .unwrap()
}
fn prepare(r: &CourseRuntime) -> (Course, Syllabus) {
    let e = CourseEngine::new(r);
    let c = r
        .store
        .create(
            "Book",
            Intake {
                baseline: "new".into(),
                goals: "learn".into(),
                study_minutes: 30,
                mode: CoverageMode::Full,
                generate_videos: false,
            },
        )
        .unwrap();
    let source = r
        .store
        .attach_source(
            &c.id,
            c.revision,
            SourceDraft {
                title: "Book".into(),
                kind: SourceKind::Pdf,
                origin: SourceOrigin::Local {
                    display_name: "book.pdf".into(),
                },
                sha256: "a".repeat(64),
                bytes: 100,
                extractor_version: "fixture".into(),
                warnings: vec![],
            },
            vec![
                SourceSection {
                    ordinal: 0,
                    locator: Locator::Pdf { page: 1 },
                    status: SectionStatus::Ready,
                    text: "early evidence".into(),
                },
                SourceSection {
                    ordinal: 1,
                    locator: Locator::Pdf { page: 999 },
                    status: SectionStatus::Ready,
                    text: "late book sentinel".into(),
                },
            ],
        )
        .unwrap();
    let c = r.store.get(&c.id).unwrap();
    let provider = ProviderDisclosure {
        provider: "fixture".into(),
        model: "deterministic".into(),
        destination: "https://example.com/v1".into(),
        config_fingerprint: "b".repeat(64),
    };
    let d = r
        .store
        .analysis_disclosure(&c.id, c.revision, provider.clone())
        .unwrap();
    let g = r
        .store
        .save_analysis_grant(
            &d,
            AnalysisAuthorization {
                source_fingerprint: d.source_fingerprint.clone(),
                provider_fingerprint: provider.config_fingerprint.clone(),
                budget: Budget {
                    currency: "USD".into(),
                    limit_micros: 10,
                },
                accept_unknown_pricing: true,
                allow_external_processing: true,
                pricing: PricingPolicy::NoProviderCharge {
                    currency: "USD".into(),
                    provenance: "explicit deterministic fixture".into(),
                    acknowledged: true,
                },
            },
        )
        .unwrap();
    let ids = vec![source.evidence_id(0), source.evidence_id(1)];
    let batch = e
        .publish_json(&AnalysisBatch {
            schema_version: 1,
            batch_id: "batch".into(),
            input_evidence_ids: ids.clone(),
            summaries: ids
                .iter()
                .map(|id| AnalysisSummary {
                    evidence_id: id.clone(),
                    summary: "fixture summary".into(),
                    role: None,
                    issues: vec![],
                })
                .collect(),
            provider: provider.clone(),
        })
        .unwrap();
    let coverage = e
        .publish_json(
            &ids.iter()
                .map(|id| CoverageEntry {
                    evidence_id: id.clone(),
                    category: CoverageCategory::Included,
                    lesson_ids: vec!["lesson".into()],
                    reason: None,
                })
                .collect::<Vec<_>>(),
        )
        .unwrap();
    let manifest = e
        .publish_json(&AnalysisManifest {
            schema_version: 1,
            source_fingerprint: d.source_fingerprint.clone(),
            batches: vec![batch],
            processed_evidence_ids: ids.clone(),
            coverage: coverage.clone(),
            complete: true,
            prompt_version: "fixture-1".into(),
        })
        .unwrap();
    e.record_analysis(&c.id, c.revision, &g, &manifest, &["lesson".into()])
        .unwrap();
    let unknown = PriceEstimate {
        currency: None,
        estimated_micros: None,
        maximum_micros: None,
        basis: "user must supply tariff".into(),
        known: false,
    };
    let syllabus = Syllabus {
        schema_version: 1,
        title: "Book".into(),
        source_fingerprint: d.source_fingerprint,
        analysis_manifest: manifest,
        coverage,
        lessons: vec![LessonPlan {
            id: "lesson".into(),
            title: "Study".into(),
            objectives: vec!["understand the source".into()],
            prerequisites: vec![],
            study_minutes: 30,
            evidence_ids: ids,
            video: VideoSelection {
                selected: false,
                rationale: None,
                estimated_seconds: None,
                estimate: unknown.clone(),
            },
        }],
        exclusions: vec![],
        conflicts: vec![],
        provider,
        production_estimate: unknown,
        prompt_version: "fixture-1".into(),
    };
    (c, syllabus)
}
#[test]
fn budget_only_amendment_does_not_erase_manual_reading_progress() {
    let dir = tempfile::tempdir().unwrap();
    let r = runtime(&dir.path().join("db"));
    let (c, syllabus) = prepare(&r);
    let e = CourseEngine::new(&r);
    let c = e
        .plan_save(&c.id, c.revision, c.intake, syllabus.clone())
        .unwrap();
    let pricing = PricingPolicy::NoProviderCharge {
        currency: "USD".into(),
        provenance: "fixture".into(),
        acknowledged: true,
    };
    e.plan_approve(
        &c.id,
        c.revision,
        &c.fingerprint,
        &syllabus.provider.config_fingerprint,
        Budget {
            currency: "USD".into(),
            limit_micros: 1,
        },
        pricing.clone(),
    )
    .unwrap();
    r.store
        .save_reading_progress(
            &c.id,
            c.revision,
            ManualProgress {
                revision: c.revision,
                last_lesson_id: Some("lesson".into()),
                position: 0.5,
                completed_lesson_ids: vec!["lesson".into()],
            },
        )
        .unwrap();
    let a = e
        .plan_approve(
            &c.id,
            c.revision,
            &c.fingerprint,
            &syllabus.provider.config_fingerprint,
            Budget {
                currency: "USD".into(),
                limit_micros: 2,
            },
            pricing,
        )
        .unwrap();
    let progress = r.store.reading_progress(&c.id).unwrap();
    assert_eq!(progress.revision, a.revision);
    assert_eq!(progress.position, 0.5);
    assert_eq!(progress.completed_lesson_ids, vec!["lesson"]);
}
#[test]
fn self_prerequisite_is_not_an_editable_valid_syllabus() {
    let dir = tempfile::tempdir().unwrap();
    let r = runtime(&dir.path().join("db"));
    let (c, mut syllabus) = prepare(&r);
    syllabus.lessons[0].prerequisites = vec!["lesson".into()];
    assert!(CourseEngine::new(&r)
        .plan_save(&c.id, c.revision, c.intake, syllabus)
        .is_err());
}
#[test]
fn saved_library_preserves_late_coverage_and_manual_progress_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let r = runtime(&path);
    let (c, syllabus) = prepare(&r);
    let e = CourseEngine::new(&r);
    let saved = e
        .plan_save(&c.id, c.revision, c.intake.clone(), syllabus.clone())
        .unwrap();
    assert!(e
        .plan_save(&c.id, c.revision, c.intake, syllabus.clone())
        .is_err());
    assert!(e.plan_get(&saved.id).unwrap().analysis_complete);
    let page = e.coverage_get(&saved.id, saved.revision, 1, 1).unwrap();
    assert_eq!(page.total, 2);
    assert!(page.entries[0].evidence_id.ends_with(":1"));
    assert!(e.coverage_get(&saved.id, saved.revision, 0, 101).is_err());
    let foreign = r.store.create("foreign", saved.intake.clone()).unwrap();
    assert!(e
        .plan_save(
            &foreign.id,
            foreign.revision,
            foreign.intake,
            syllabus.clone()
        )
        .is_err());
    assert!(e
        .plan_approve(
            &saved.id,
            saved.revision,
            &saved.fingerprint,
            &"c".repeat(64),
            Budget {
                currency: "USD".into(),
                limit_micros: 10
            },
            PricingPolicy::NoProviderCharge {
                currency: "USD".into(),
                provenance: "fixture".into(),
                acknowledged: true
            }
        )
        .is_err());
    let approval = e
        .plan_approve(
            &saved.id,
            saved.revision,
            &saved.fingerprint,
            &syllabus.provider.config_fingerprint,
            Budget {
                currency: "USD".into(),
                limit_micros: 10,
            },
            PricingPolicy::NoProviderCharge {
                currency: "USD".into(),
                provenance: "fixture".into(),
                acknowledged: true,
            },
        )
        .unwrap();
    assert_eq!(
        r.store.production_pricing(&approval.id).unwrap().currency(),
        "USD"
    );
    let progress = ManualProgress {
        revision: saved.revision,
        last_lesson_id: Some("lesson".into()),
        position: 0.75,
        completed_lesson_ids: vec!["lesson".into()],
    };
    r.store
        .save_reading_progress(&saved.id, saved.revision, progress.clone())
        .unwrap();
    drop(r);
    let r = runtime(&path);
    assert_eq!(r.store.reading_progress(&saved.id).unwrap(), progress);
    assert_eq!(
        CourseEngine::new(&r)
            .coverage_get(&saved.id, saved.revision, 0, 100)
            .unwrap()
            .total,
        2
    );
}
