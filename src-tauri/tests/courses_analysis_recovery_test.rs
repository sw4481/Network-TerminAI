#![cfg(unix)]
//! Real isolated protocol and ledger; provider completions are local deterministic fixtures.
use ccie_terminal_lib::courses::{engine::*, runtime::CourseRuntime, store::*, worker::*};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc};

fn config() -> ProviderConfig {
    ProviderConfig {
        provider: "vllm".into(),
        model: "fixture".into(),
        api_key: None,
        base_url: Some("http://localhost:8000/v1".into()),
    }
}
fn worker(failure: &str) -> WorkerSupervisor {
    let script = r#"
import json,sys
r=json.loads(sys.stdin.readline()); p=r['inference']['prompt']; key=r['task_id']
finish='stop'
if key.startswith('summary_'):
 data=json.loads(p.split('DATA:\n',1)[1]); c={'grounding_contract':'source_roles_v1','summaries':[{'evidence_id':i,'summary':t,'issues':[],'role':'substantive'} for i,t in data]}
elif key.startswith('plan_'):
 data=json.loads(p.split('DATA:\n',1)[1]); c={'lessons':[{'title':'Grounded','objectives':['Understand'],'prerequisites':[],'study_minutes':10,'evidence_ids':[s['evidence_id'] for s in data],'video_rationale':None,'video_seconds':None}],'synopsis':'All retained topics'}
else:
 data=json.loads(p.split('DATA:\n',1)[1]); c={'title':'Recovered','lesson_order':[l['id'] for l in data['lessons']],'conflicts':[]}
if r.get('curriculum') and key.startswith('plan_'):
 c['coverage']={i:[n for n,l in enumerate(c['lessons']) if i in l['evidence_ids']] for i in r['curriculum']['evidence_ids']}
 c['coverage_contract']='source_anchors_v1'
 for l in c['lessons']:
  l['primary_evidence_id']=l['evidence_ids'][0]; del l['evidence_ids']
content=json.dumps(c)
if r['attempt']==1:
 if key=='summary_roles_v1_0':
  if FAILURE in ('json','legacy'): content='{'
  if FAILURE=='truncated': finish='length'
  if FAILURE=='coverage': content=json.dumps({'summaries':[]})
 if key=='plan_roles_v1_0' and FAILURE=='plan':
  c['lessons'][0]['title']=''; content=json.dumps(c)
 if key=='course_synthesis_roles_v1' and FAILURE=='synthesis':
  c['lesson_order']=['invented']; content=json.dumps(c)
print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=key,attempt=r['attempt'],type='completed',result={'content':content,'usage':{'input_tokens':12,'output_tokens':4,'provider_request_id':'fixture'},'finish_reason':finish})))
"#;
    WorkerSupervisor::trusted_script(
        PathBuf::from("/usr/bin/python3"),
        format!("FAILURE={failure:?}\n{script}"),
    )
    .unwrap()
}

#[tokio::test]
async fn malformed_truncated_and_invalid_coverage_analysis_resume_with_accounted_attempts() {
    for failure in [
        "json",
        "truncated",
        "coverage",
        "plan",
        "synthesis",
        "legacy",
    ] {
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
                    bytes: 12,
                    extractor_version: "fixture".into(),
                    warnings: vec![],
                },
                vec![SourceSection {
                    ordinal: 0,
                    locator: Locator::Lines { start: 1, end: 1 },
                    status: SectionStatus::Ready,
                    text: "Retained source".into(),
                }],
            )
            .unwrap();
        let c = runtime.store.get(&c.id).unwrap();
        let d = runtime
            .store
            .analysis_disclosure(&c.id, c.revision, public_provider(&config()).unwrap())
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
                        provenance: "Fixture tariff, no remote provider".into(),
                    },
                },
            )
            .unwrap();
        let engine = CourseEngine::new(&runtime);
        let w = worker(failure);
        assert!(engine
            .analyze_all(&c.id, &grant, || Ok(config()), &w, ProbeCancellation::new())
            .await
            .is_err());
        assert_eq!(
            runtime.store.cost_summary(&c.id).unwrap().known_micros,
            match failure {
                "plan" => 32,
                "synthesis" => 48,
                _ => 16,
            }
        );
        if failure == "legacy" {
            // Simulate an unusable receipt mistakenly checkpointed before validation.
            // Historical pre-role keys are covered separately and must never be rewritten.
            let receipt = serde_json::to_vec(&serde_json::json!({"content":"{", "usage":{
                "input_tokens":12,"output_tokens":4,"provider_request_id":"fixture"},"finish_reason":"stop"})).unwrap();
            let source = dir.path().join("receipt");
            std::fs::write(&source, &receipt).unwrap();
            let hash = format!("{:x}", Sha256::digest(&receipt));
            let artifact = runtime
                .assets
                .publish(
                    std::fs::File::open(&source).unwrap(),
                    receipt.len() as u64,
                    &hash,
                )
                .unwrap();
            let body = serde_json::to_string(&ArtifactRef {
                sha256: artifact.sha256,
                bytes: artifact.bytes,
            })
            .unwrap();
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute(
                "INSERT INTO course_analysis_checkpoints VALUES (?1,'summary_roles_v1_0',?2)",
                rusqlite::params![grant.id, body],
            )
            .unwrap();
        }
        let recovered = engine
            .analyze_all(&c.id, &grant, || Ok(config()), &w, ProbeCancellation::new())
            .await
            .unwrap_or_else(|e| panic!("{failure} must recover on explicit resume: {e:#}"));
        assert!(engine.plan_get(&c.id).unwrap().analysis_complete);
        assert!(
            recovered.active_approval_id.is_none(),
            "analysis must never approve production"
        );
        let cost = runtime.store.cost_summary(&c.id).unwrap();
        assert_eq!(
            cost.known_micros, 64,
            "failed response and three successful calls all remain charged"
        );
        assert_eq!(cost.unknown_count, 0);
    }
}
