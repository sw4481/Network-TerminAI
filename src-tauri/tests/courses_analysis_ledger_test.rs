//! Actual SQLite, separate consent and cumulative liability; no provider calls.
use ccie_terminal_lib::courses::{engine::*, store::*};
use parking_lot::Mutex;
use std::sync::Arc;
fn fixture() -> (tempfile::TempDir, CourseStore, Course, ProviderDisclosure) {
    let dir = tempfile::tempdir().unwrap();
    let store = CourseStore::new(Arc::new(Mutex::new(
        ccie_terminal_lib::db::open_and_migrate(&dir.path().join("db")).unwrap(),
    )));
    let c = store
        .create(
            "Book",
            Intake {
                baseline: "beginner".into(),
                goals: "understand".into(),
                study_minutes: 60,
                mode: CoverageMode::Full,
                generate_videos: false,
            },
        )
        .unwrap();
    store
        .attach_source(
            &c.id,
            c.revision,
            SourceDraft {
                title: "book".into(),
                kind: SourceKind::Pdf,
                origin: SourceOrigin::Local {
                    display_name: "book.pdf".into(),
                },
                sha256: "a".repeat(64),
                bytes: 10,
                extractor_version: "test".into(),
                warnings: vec![],
            },
            vec![SourceSection {
                ordinal: 0,
                locator: Locator::Pdf { page: 1 },
                status: SectionStatus::Ready,
                text: "whole source sentinel".into(),
            }],
        )
        .unwrap();
    let c = store.get(&c.id).unwrap();
    (
        dir,
        store,
        c,
        ProviderDisclosure {
            provider: "test".into(),
            model: "fixture".into(),
            destination: "https://example.com/v1".into(),
            config_fingerprint: "b".repeat(64),
        },
    )
}
fn grant(s: &CourseStore, c: &Course, p: &ProviderDisclosure, limit: i64) -> AnalysisGrant {
    let d = s.analysis_disclosure(&c.id, c.revision, p.clone()).unwrap();
    s.save_analysis_grant(
        &d,
        AnalysisAuthorization {
            source_fingerprint: d.source_fingerprint.clone(),
            provider_fingerprint: p.config_fingerprint.clone(),
            budget: Budget {
                currency: "USD".into(),
                limit_micros: limit,
            },
            accept_unknown_pricing: true,
            allow_external_processing: true,
            pricing: PricingPolicy::Metered {
                currency: "USD".into(),
                input_micros_per_million: 1_000_000,
                output_micros_per_million: 1_000_000,
                provenance: "explicit fixture rate".into(),
            },
        },
    )
    .unwrap()
}
#[test]
fn analysis_consent_has_exclusive_submission_and_course_total_accounting() {
    let (_dir, s, c, p) = fixture();
    let g = grant(&s, &c, &p, 10);
    assert!(s.get(&c.id).unwrap().active_approval_id.is_none());
    assert!(s.get(&c.id).unwrap().plan.is_none());
    let held = s
        .reserve_analysis_cost(
            &c.id,
            &g.id,
            &p.config_fingerprint,
            "batch",
            1,
            "request",
            3,
            2,
        )
        .unwrap();
    assert_eq!(held.max_micros, 5);
    assert!(s
        .submit_analysis_cost(&c.id, "request", &"c".repeat(64))
        .is_err());
    s.submit_analysis_cost(&c.id, "request", &p.config_fingerprint)
        .unwrap();
    assert!(s
        .submit_analysis_cost(&c.id, "request", &p.config_fingerprint)
        .is_err());
    s.settle_cost(
        &c.id,
        "request",
        Some(4),
        Usage {
            input_tokens: Some(2),
            output_tokens: Some(2),
            provider_request_id: None,
        },
    )
    .unwrap();
    let summary = s.cost_summary(&c.id).unwrap();
    assert_eq!(
        (summary.known_micros, summary.remaining_micros),
        (4, Some(6))
    );
    assert!(s
        .reserve_analysis_cost(&c.id, &g.id, &p.config_fingerprint, "next", 1, "next", 4, 3)
        .is_err());
    s.save_plan(
        &c.id,
        c.intake.clone(),
        serde_json::json!({"fixture":"legacy foundation API"}),
    )
    .unwrap();
    assert!(s
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 3
            }
        )
        .is_err());
    s.approve(
        &c.id,
        Budget {
            currency: "USD".into(),
            limit_micros: 10,
        },
    )
    .unwrap();
    assert!(s
        .reserve_analysis_cost(&c.id, &g.id, &p.config_fingerprint, "late", 1, "late", 1, 1)
        .is_err());
}
#[test]
fn metered_settlement_uses_authorized_tariff_and_missing_usage_blocks() {
    let (_dir, s, c, p) = fixture();
    let g = grant(&s, &c, &p, 20);
    s.reserve_analysis_cost(
        &c.id,
        &g.id,
        &p.config_fingerprint,
        "batch",
        1,
        "sent",
        2,
        2,
    )
    .unwrap();
    s.submit_analysis_cost(&c.id, "sent", &p.config_fingerprint)
        .unwrap();
    assert_eq!(
        s.settle_priced_cost(&c.id, "sent", Usage::default())
            .unwrap()
            .state,
        CostState::Unknown
    );
    assert!(s
        .reserve_analysis_cost(
            &c.id,
            &g.id,
            &p.config_fingerprint,
            "next",
            1,
            "blocked",
            1,
            1
        )
        .is_err());
    let e = s
        .settle_priced_cost(
            &c.id,
            "sent",
            Usage {
                input_tokens: Some(1),
                output_tokens: Some(2),
                provider_request_id: Some("provider-id".into()),
            },
        )
        .unwrap();
    assert_eq!(e.actual_micros, Some(3));
    s.reserve_analysis_cost(
        &c.id,
        &g.id,
        &p.config_fingerprint,
        "next",
        1,
        "allowed",
        1,
        1,
    )
    .unwrap();
}
#[test]
fn restart_unknown_liability_blocks_new_grants_and_old_grant_cannot_dispatch() {
    let (_dir, s, c, p) = fixture();
    let g = grant(&s, &c, &p, 20);
    s.reserve_analysis_cost(
        &c.id,
        &g.id,
        &p.config_fingerprint,
        "batch",
        1,
        "sent",
        2,
        2,
    )
    .unwrap();
    s.submit_analysis_cost(&c.id, "sent", &p.config_fingerprint)
        .unwrap();
    s.reserve_analysis_cost(
        &c.id,
        &g.id,
        &p.config_fingerprint,
        "pending",
        1,
        "held",
        2,
        2,
    )
    .unwrap();
    assert_eq!(s.reconcile_costs().unwrap(), 2);
    let summary = s.cost_summary(&c.id).unwrap();
    assert_eq!((summary.unknown_count, summary.held_micros), (1, 4));
    let newer = grant(&s, &c, &p, 20);
    assert!(s
        .reserve_analysis_cost(
            &c.id,
            &g.id,
            &p.config_fingerprint,
            "new",
            1,
            "old_grant",
            1,
            1
        )
        .is_err());
    assert!(s
        .reserve_analysis_cost(
            &c.id,
            &newer.id,
            &p.config_fingerprint,
            "new",
            1,
            "unknown_block",
            1,
            1
        )
        .is_err());
    assert!(s.release_cost(&c.id, "sent").is_err());
    // Late reported truth remains charged, even after a superseding grant.
    s.settle_cost(&c.id, "sent", Some(3), Usage::default())
        .unwrap();
    s.reserve_analysis_cost(
        &c.id,
        &newer.id,
        &p.config_fingerprint,
        "new",
        1,
        "now_allowed",
        1,
        1,
    )
    .unwrap();
}
