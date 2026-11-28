#![cfg(unix)]
//! Synthetic requests through the public engine and isolated worker; no provider calls.
use ccie_terminal_lib::courses::{engine::*, runtime::CourseRuntime, store::*, worker::*};
use parking_lot::Mutex;
use std::{path::PathBuf, sync::Arc};

#[tokio::test]
async fn approved_mode_bounds_prompt_and_incomplete_paid_receipt_is_diagnostic_not_checkpoint() {
    for mode in [CoverageMode::Concise, CoverageMode::Full] {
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
                "Synthetic",
                Intake {
                    baseline: "new".into(),
                    goals: "understand source".into(),
                    study_minutes: 30,
                    mode: mode.clone(),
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
                    title: "Synthetic".into(),
                    kind: SourceKind::Txt,
                    origin: SourceOrigin::Local {
                        display_name: "fixture.txt".into(),
                    },
                    sha256: "a".repeat(64),
                    bytes: 21,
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
        let provider = public_provider(&config()).unwrap();
        let disclosure = runtime
            .store
            .analysis_disclosure(&course.id, course.revision, provider.clone())
            .unwrap();
        let pricing = PricingPolicy::Metered {
            currency: "USD".into(),
            input_micros_per_million: 1_000_000,
            output_micros_per_million: 1_000_000,
            provenance: "Synthetic tariff".into(),
        };
        let budget = Budget {
            currency: "USD".into(),
            limit_micros: 1_000_000,
        };
        let grant = runtime
            .store
            .save_analysis_grant(
                &disclosure,
                AnalysisAuthorization {
                    source_fingerprint: disclosure.source_fingerprint.clone(),
                    provider_fingerprint: disclosure.provider.config_fingerprint.clone(),
                    budget: budget.clone(),
                    pricing: pricing.clone(),
                    accept_unknown_pricing: true,
                    allow_external_processing: true,
                },
            )
            .unwrap();
        let script = r#"
import json,sys
r=json.loads(sys.stdin.readline()); p=r['inference']['prompt']; task=r['task_id']; finish='stop'
if task.startswith('summary_'):
 data=json.loads(p.split('DATA:\n',1)[1]); c={'grounding_contract':'source_roles_v1','summaries':[{'evidence_id':i,'summary':t,'issues':[],'role':'substantive'} for i,t in data]}
elif task.startswith('plan_'):
 data=json.loads(p.split('DATA:\n',1)[1]); c={'lessons':[{'title':'Grounded','objectives':['understand'],'prerequisites':[],'study_minutes':10,'evidence_ids':[s['evidence_id'] for s in data],'video_rationale':None,'video_seconds':None}],'synopsis':'Synthetic source'}
elif task=='course_synthesis_roles_v1':
 data=json.loads(p.split('DATA:\n',1)[1]); c={'title':'Synthetic course','lesson_order':[l['id'] for l in data['lessons']],'conflicts':[]}
elif task.startswith('lesson_'):
 assert p.startswith('Write the ENTIRE grounded lesson upfront')
 assert '400-600 total prose words' in p if CONCISE else '900-1200 total prose words' in p
 if CONCISE:
  assert all(s in p for s in ['200-300 words','exactly one fully worked example about 100-150 words','2-3 short misconceptions','optionally one brief static diagram'])
 assert 'at most 20 words' in p and 'Every assigned evidence ID' in p
 assert 'Include detailed explanations' not in p
 json.loads(p.split(' Plan DATA: ',1)[1].split('. Source DATA: ',1)[0])
 json.loads(p.split('. Source DATA: ',1)[1])
 c=None; finish='length'
else: raise AssertionError(task)
if r.get('curriculum') and task.startswith('plan_'):
 c['coverage']={i:[n for n,l in enumerate(c['lessons']) if i in l['evidence_ids']] for i in r['curriculum']['evidence_ids']}
 c['coverage_contract']='source_anchors_v1'
 for l in c['lessons']:
  l['primary_evidence_id']=l['evidence_ids'][0]; del l['evidence_ids']
print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=task,attempt=r['attempt'],type='completed',result={'content':'{"explanation_markdown":' if finish=='length' else json.dumps(c),'usage':{'input_tokens':12,'output_tokens':16384 if finish=='length' else 4,'provider_request_id':'synthetic'},'finish_reason':finish})))
"#;
        let worker = WorkerSupervisor::trusted_script(
            PathBuf::from("/usr/bin/python3"),
            format!(
                "CONCISE={}\n{script}",
                if mode == CoverageMode::Concise {
                    "True"
                } else {
                    "False"
                }
            ),
        )
        .unwrap();
        let engine = CourseEngine::new(&runtime);
        let saved = engine
            .analyze_all(
                &course.id,
                &grant,
                || Ok(config()),
                &worker,
                ProbeCancellation::new(),
            )
            .await
            .unwrap_or_else(|e| panic!("analysis: {e:?}"));
        let approval = engine
            .plan_approve(
                &course.id,
                saved.revision,
                &saved.fingerprint,
                &provider.config_fingerprint,
                budget,
                pricing,
            )
            .unwrap();
        let before = runtime.store.costs_get(&course.id, saved.revision).unwrap();
        let error = engine
            .generate_all(
                &course.id,
                saved.revision,
                &approval.id,
                || Ok(config()),
                &worker,
                ProbeCancellation::new(),
            )
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "provider output incomplete; explicit retry required"
        );
        let syllabus: Syllabus = serde_json::from_value(approval.plan.clone()).unwrap();
        let task = runtime
            .store
            .get_task(&course.id, &lesson_task_key(&syllabus.lessons[0].id))
            .unwrap();
        assert_eq!(task.status, TaskStatus::Failed);
        assert!(task.checkpoint.is_none());
        assert!(task.checkpoint_attempt.is_none());
        let diagnostic = task.result.as_ref().unwrap();
        assert!(diagnostic.get("receipt").is_some());
        assert_eq!(
            diagnostic["reason"],
            "provider output incomplete; explicit retry required"
        );
        let costs = runtime.store.costs_get(&course.id, saved.revision).unwrap();
        assert_eq!(costs.len(), before.len() + 1);
        let paid = costs
            .iter()
            .find(|c| c.usage.output_tokens == Some(16384))
            .unwrap();
        assert_eq!(paid.state, CostState::Known);
        assert_eq!(paid.actual_micros, Some(16396));

        // Emulate an older version that checkpointed a truncated provider receipt.
        let retry = runtime
            .store
            .retry(&course.id, &task.key, &approval.id)
            .unwrap();
        runtime
            .store
            .checkpoint(
                &course.id,
                &approval.id,
                &task.key,
                retry.attempt,
                serde_json::json!({"receipt": diagnostic["receipt"]}),
            )
            .unwrap();
        runtime
            .store
            .resume(
                &course.id,
                &support_task_key(&syllabus.lessons[0].id),
                &approval.id,
            )
            .unwrap();
        let replay_error = engine
            .generate_all(
                &course.id,
                saved.revision,
                &approval.id,
                || Ok(config()),
                &worker,
                ProbeCancellation::new(),
            )
            .await
            .unwrap_err();
        assert_eq!(
            replay_error.to_string(),
            "incomplete provider output; explicit retry required"
        );
        assert_eq!(
            runtime
                .store
                .costs_get(&course.id, saved.revision)
                .unwrap()
                .len(),
            costs.len()
        );
    }
}
