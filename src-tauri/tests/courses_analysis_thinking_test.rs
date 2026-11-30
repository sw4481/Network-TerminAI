#![cfg(unix)]
//! Real isolated worker protocol and accounting; no HTTP or saved application data.
use ccie_terminal_lib::courses::{engine::*, runtime::CourseRuntime, store::*, worker::*};
use parking_lot::Mutex;
use std::{path::PathBuf, sync::Arc};

fn config(provider: &str) -> ProviderConfig {
    ProviderConfig {
        provider: provider.into(),
        model: "fixture".into(),
        api_key: None,
        base_url: Some("http://localhost:8000/v1".into()),
    }
}

fn worker() -> WorkerSupervisor {
    WorkerSupervisor::trusted_script(PathBuf::from("/usr/bin/python3"), r#"
import json,sys
r=json.loads(sys.stdin.readline()); inference=r['inference']; key=r['task_id']
data=json.loads(inference['prompt'].split('DATA:\n',1)[1])
if key.startswith('summary_'):
 c={'grounding_contract':'source_roles_v1','summaries':[{'evidence_id':i,'summary':t,'issues':[],'role':'substantive'} for i,t in data]}
elif key.startswith('plan_'):
 c={'lessons':[{'title':'Grounded','objectives':['Understand'],'prerequisites':[],'study_minutes':10,'evidence_ids':[s['evidence_id'] for s in data],'video_rationale':None,'video_seconds':None}],'synopsis':'All retained topics'}
else:
 c={'title':'Recovered','lesson_order':[l['id'] for l in data['lessons']],'conflicts':[]}
if r.get('curriculum') and key.startswith('plan_'):
 c['coverage']={i:[n for n,l in enumerate(c['lessons']) if i in l['evidence_ids']] for i in r['curriculum']['evidence_ids']}
 c['coverage_contract']='source_anchors_v1'
 for l in c['lessons']:
  l['primary_evidence_id']=l['evidence_ids'][0]; del l['evidence_ids']
content=json.dumps(c); finish='stop'; output=4
if inference['config']['provider']=='vllm':
 # Reproduce the accounted historical failure even after the fix. Only an
 # explicit resume with the actual thinking control can complete this stage.
 if key=='plan_roles_v1_4' and (r['attempt']==1 or inference.get('thinking') is not False):
  content=''; finish='length'; output=16384
 elif r['attempt']>1 or key=='course_synthesis_roles_v1':
  assert inference.get('thinking') is False, 'vLLM analysis must disable thinking'
else:
 assert 'thinking' not in inference, 'unsupported thinking control sent'
print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=key,attempt=r['attempt'],type='completed',result={'content':content,'usage':{'input_tokens':1671,'output_tokens':output,'provider_request_id':'fixture'},'finish_reason':finish})))
"#.into()).unwrap()
}

async fn run(provider: &str) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let runtime = CourseRuntime::open(
        Arc::new(Mutex::new(
            ccie_terminal_lib::db::open_and_migrate(&path).unwrap(),
        )),
        &path,
    )
    .unwrap();
    let c = runtime
        .store
        .create(
            "Book",
            Intake {
                baseline: "new".into(),
                goals: "all".into(),
                study_minutes: 30,
                mode: CoverageMode::Full,
                generate_videos: false,
            },
        )
        .unwrap();
    runtime
        .store
        .attach_source(
            &c.id,
            c.revision,
            SourceDraft {
                title: "Book".into(),
                kind: SourceKind::Txt,
                origin: SourceOrigin::Local {
                    display_name: "book.txt".into(),
                },
                sha256: "a".repeat(64),
                bytes: 400,
                extractor_version: "fixture".into(),
                warnings: vec![],
            },
            (0..40)
                .map(|ordinal| SourceSection {
                    ordinal,
                    locator: Locator::Lines {
                        start: ordinal + 1,
                        end: ordinal + 1,
                    },
                    status: SectionStatus::Ready,
                    text: format!("Retained topic {ordinal}"),
                })
                .collect(),
        )
        .unwrap();
    let c = runtime.store.get(&c.id).unwrap();
    let d = runtime
        .store
        .analysis_disclosure(
            &c.id,
            c.revision,
            public_provider(&config(provider)).unwrap(),
        )
        .unwrap();
    let grant = runtime
        .store
        .save_analysis_grant(
            &d,
            AnalysisAuthorization {
                source_fingerprint: d.source_fingerprint.clone(),
                provider_fingerprint: d.provider.config_fingerprint.clone(),
                budget: Budget {
                    currency: "USD".into(),
                    limit_micros: 1_000_000,
                },
                accept_unknown_pricing: true,
                allow_external_processing: true,
                pricing: PricingPolicy::Metered {
                    currency: "USD".into(),
                    input_micros_per_million: 1_000_000,
                    output_micros_per_million: 1_000_000,
                    provenance: "Local fixture tariff".into(),
                },
            },
        )
        .unwrap();
    let engine = CourseEngine::new(&runtime);
    let worker = worker();
    let conn = rusqlite::Connection::open(&path).unwrap();
    let checkpoints = || -> Vec<(String, String)> {
        conn.prepare("SELECT task_key, body FROM course_analysis_checkpoints WHERE grant_id=?1 ORDER BY task_key").unwrap()
            .query_map([&grant.id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
            .collect::<rusqlite::Result<_>>().unwrap()
    };
    let mut retained = vec![];
    let mut failed = None;
    if provider == "vllm" {
        let error = engine
            .analyze_all(
                &c.id,
                &grant,
                || Ok(config(provider)),
                &worker,
                ProbeCancellation::new(),
            )
            .await
            .unwrap_err();
        assert!(format!("{error:#}").contains("provider output incomplete"));
        retained = checkpoints();
        assert_eq!(retained.len(), 9);
        assert!(!retained.iter().any(|(key, _)| key == "plan_roles_v1_4"));
        let costs = runtime.store.costs_get(&c.id, c.revision).unwrap();
        assert_eq!(costs.len(), 10, "no implicit retry");
        assert!(costs.iter().all(|e| e.state == CostState::Known));
        let entry = costs
            .iter()
            .find(|e| e.task_key == "plan_roles_v1_4")
            .unwrap();
        assert_eq!(entry.attempt, 1);
        assert_eq!(entry.usage.output_tokens, Some(16_384));
        assert_eq!(entry.actual_micros, Some(18_055));
        failed = Some(entry.clone());
        assert_eq!(runtime.store.cost_summary(&c.id).unwrap().unknown_count, 0);
    }
    let completed = engine
        .analyze_all(
            &c.id,
            &grant,
            || Ok(config(provider)),
            &worker,
            ProbeCancellation::new(),
        )
        .await
        .unwrap_or_else(|e| {
            panic!("explicit resume must complete with provider-compatible thinking control: {e:#}")
        });
    assert!(engine.plan_get(&c.id).unwrap().analysis_complete);
    assert!(completed.active_approval_id.is_none());
    let costs = runtime.store.costs_get(&c.id, completed.revision).unwrap();
    assert!(costs.iter().all(|e| e.state == CostState::Known));
    assert_eq!(costs.len(), if provider == "vllm" { 12 } else { 11 });
    assert_eq!(checkpoints().len(), 11);
    for checkpoint in retained {
        assert!(
            checkpoints().contains(&checkpoint),
            "original checkpoint retained unchanged"
        );
        assert_eq!(
            costs.iter().filter(|e| e.task_key == checkpoint.0).count(),
            1,
            "checkpoint must not redispatch"
        );
    }
    if let Some(failed) = failed {
        assert!(
            costs.contains(&failed),
            "original failed attempt and charge retained"
        );
        let resumed = costs
            .iter()
            .find(|e| e.task_key == "plan_roles_v1_4" && e.attempt == 2)
            .unwrap();
        assert_ne!(resumed.request_id, failed.request_id);
        assert_eq!(resumed.actual_micros, Some(1675));
        assert_eq!(
            runtime.store.cost_summary(&c.id).unwrap().known_micros,
            18_055 + 11 * 1675
        );
    }
    assert_eq!(
        runtime.store.analysis_grant(&grant.id).unwrap().provider,
        d.provider
    );
}

#[tokio::test]
async fn vllm_length_failure_resumes_without_redispatching_nine_checkpoints() {
    run("vllm").await;
}

#[tokio::test]
async fn non_vllm_analysis_omits_unsupported_thinking_control() {
    run("ollama").await;
}
