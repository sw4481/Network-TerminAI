#![cfg(unix)]
//! Real isolated-child failures use the immutable tariff, not invented usage.
use ccie_terminal_lib::courses::{engine::*, runtime::CourseRuntime, store::*, worker::*};
use parking_lot::Mutex;
use std::{path::PathBuf, sync::Arc};

#[tokio::test]
async fn provider_failure_preserves_metered_liability_but_settles_explicitly_free_cost() {
    for free in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let runtime = CourseRuntime::open(
            Arc::new(Mutex::new(
                ccie_terminal_lib::db::open_and_migrate(&path).unwrap(),
            )),
            &path,
        )
        .unwrap();
        let course = runtime
            .store
            .create(
                "Failure pricing",
                Intake {
                    baseline: "new".into(),
                    goals: "Learn retained source".into(),
                    study_minutes: 30,
                    mode: CoverageMode::Full,
                    generate_videos: false,
                },
            )
            .unwrap();
        runtime
            .store
            .attach_source(
                &course.id,
                course.revision,
                SourceDraft {
                    title: "Synthetic source".into(),
                    kind: SourceKind::Txt,
                    origin: SourceOrigin::Local {
                        display_name: "fixture.txt".into(),
                    },
                    sha256: "a".repeat(64),
                    bytes: 20,
                    extractor_version: "fixture".into(),
                    warnings: vec![],
                },
                vec![SourceSection {
                    ordinal: 0,
                    locator: Locator::Lines { start: 1, end: 1 },
                    status: SectionStatus::Ready,
                    text: "Synthetic source text".into(),
                }],
            )
            .unwrap();
        let course = runtime.store.get(&course.id).unwrap();
        let config = || ProviderConfig {
            provider: "vllm".into(),
            model: "fixture".into(),
            api_key: None,
            base_url: Some("http://localhost:8000/v1".into()),
        };
        let disclosure = runtime
            .store
            .analysis_disclosure(
                &course.id,
                course.revision,
                public_provider(&config()).unwrap(),
            )
            .unwrap();
        let pricing = if free {
            PricingPolicy::NoProviderCharge {
                currency: "USD".into(),
                provenance: "Explicit synthetic zero-charge agreement".into(),
                acknowledged: true,
            }
        } else {
            PricingPolicy::Metered {
                currency: "USD".into(),
                input_micros_per_million: 1_000_000,
                output_micros_per_million: 1_000_000,
                provenance: "Synthetic metered tariff".into(),
            }
        };
        let grant = runtime
            .store
            .save_analysis_grant(
                &disclosure,
                AnalysisAuthorization {
                    source_fingerprint: disclosure.source_fingerprint.clone(),
                    provider_fingerprint: disclosure.provider.config_fingerprint.clone(),
                    budget: Budget {
                        currency: "USD".into(),
                        limit_micros: 1_000_000,
                    },
                    pricing,
                    accept_unknown_pricing: true,
                    allow_external_processing: true,
                },
            )
            .unwrap();
        let worker = WorkerSupervisor::trusted_script(PathBuf::from("/usr/bin/python3"), "import sys,json\nr=json.loads(sys.stdin.readline())\nprint(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],type='error',error=dict(code='provider_timeout',message='PRIVATE_CANARY'))))".into()).unwrap();
        let error = CourseEngine::new(&runtime)
            .analyze_all(
                &course.id,
                &grant,
                || Ok(config()),
                &worker,
                ProbeCancellation::new(),
            )
            .await
            .unwrap_err();
        assert!(!error.to_string().contains("PRIVATE_CANARY"));
        assert_eq!(
            error.downcast_ref::<WorkerError>().unwrap().code,
            "provider_timeout"
        );
        let costs = runtime
            .store
            .costs_get(&course.id, course.revision)
            .unwrap();
        assert_eq!(costs.len(), 1);
        assert_eq!(costs[0].usage.input_tokens, None);
        assert_eq!(costs[0].usage.output_tokens, None);
        assert_eq!(costs[0].usage.provider_request_id, None);
        assert_eq!(
            costs[0].state,
            if free {
                CostState::Known
            } else {
                CostState::Unknown
            }
        );
        assert_eq!(costs[0].actual_micros, if free { Some(0) } else { None });
    }
}
