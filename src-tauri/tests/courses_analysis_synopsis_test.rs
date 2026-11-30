#![cfg(unix)]
//! Prompt-contract regression with real worker/ledger; not proof of model compliance.
use ccie_terminal_lib::courses::{engine::*, runtime::CourseRuntime, store::*, worker::*};
use parking_lot::Mutex;
use std::{path::PathBuf, sync::Arc};

fn config() -> ProviderConfig {
    ProviderConfig {
        provider: "vllm".into(),
        model: "fixture".into(),
        api_key: None,
        base_url: Some("http://localhost:8000/v1".into()),
    }
}

fn worker(unicode_oversize: bool) -> WorkerSupervisor {
    let script = r#"
import json,sys
r=json.loads(sys.stdin.readline()); p=r['inference']['prompt']; key=r['task_id']
data=json.loads(p.split('DATA:\n',1)[1])
if key.startswith('summary_'):
 c={'grounding_contract':'source_roles_v1','summaries':[{'evidence_id':i,'summary':t,'issues':[],'role':'substantive'} for i,t in data]}
elif key.startswith('plan_'):
 targets=('20–35 words','<=200 UTF-8 bytes') if 'curriculum' in r else ('40–60 words','<=500 UTF-8 bytes')
 compact=all(s in p for s in ('outline metadata', '1–16 lessons', 'hard limit 1000 UTF-8 bytes', 'not expanded teaching', 'do not repeat every lesson')+targets)
 synopsis='x'*1453
 if r['attempt']>1 and compact:
  synopsis='界'*334 if UNICODE_OVERSIZE else 'Compact topic index'
 assert len(('界'*334))<1000 and len(('界'*334).encode('utf-8'))>1000
 c={'lessons':[{'title':'Topic '+str(n),'objectives':['Understand'],'prerequisites':[],'study_minutes':10,'evidence_ids':[s['evidence_id']],'video_rationale':None,'video_seconds':None} for n,s in enumerate(data)],'synopsis':synopsis}
else:
 c={'title':'Recovered','lesson_order':[l['id'] for l in data['lessons']],'conflicts':[]}
if r.get('curriculum') and key.startswith('plan_'):
 c['coverage']={i:[n for n,l in enumerate(c['lessons']) if i in l['evidence_ids']] for i in r['curriculum']['evidence_ids']}
 c['coverage_contract']='source_anchors_v1'
 for l in c['lessons']:
  l['primary_evidence_id']=l['evidence_ids'][0]; del l['evidence_ids']
print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=key,attempt=r['attempt'],type='completed',result={'content':json.dumps(c),'usage':{'input_tokens':12,'output_tokens':4,'provider_request_id':'fixture'},'finish_reason':'stop'})))
"#;
    WorkerSupervisor::trusted_script(
        PathBuf::from("/usr/bin/python3"),
        format!(
            "UNICODE_OVERSIZE={}\n{script}",
            if unicode_oversize { "True" } else { "False" }
        ),
    )
    .unwrap()
}

async fn run(unicode_oversize: bool) {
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
                bytes: 80,
                extractor_version: "fixture".into(),
                warnings: vec![],
            },
            (0..8)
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
    let disclosure = runtime
        .store
        .analysis_disclosure(&c.id, c.revision, public_provider(&config()).unwrap())
        .unwrap();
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
    let conn = rusqlite::Connection::open(&path).unwrap();
    let checkpoints = || -> Vec<(String, String)> {
        conn.prepare("SELECT task_key,body FROM course_analysis_checkpoints WHERE grant_id=?1 ORDER BY task_key").unwrap()
            .query_map([&grant.id], |r| Ok((r.get(0)?,r.get(1)?))).unwrap()
            .collect::<rusqlite::Result<_>>().unwrap()
    };
    let engine = CourseEngine::new(&runtime);
    let w = worker(unicode_oversize);
    let error = engine
        .analyze_all(&c.id, &grant, || Ok(config()), &w, ProbeCancellation::new())
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("invalid bounded curriculum fragment"));
    let retained = checkpoints();
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0].0, "summary_roles_v1_0");
    let before = runtime.store.costs_get(&c.id, c.revision).unwrap();
    assert_eq!(before.len(), 2, "no implicit retry");
    assert!(before.iter().all(|e| e.state == CostState::Known));
    let failed = before
        .iter()
        .find(|e| e.task_key == "plan_roles_v1_0")
        .unwrap()
        .clone();
    assert_eq!(failed.actual_micros, Some(16));
    let resumed = engine
        .analyze_all(&c.id, &grant, || Ok(config()), &w, ProbeCancellation::new())
        .await;
    let revision = if unicode_oversize {
        assert!(
            format!("{:#}", resumed.unwrap_err()).contains("invalid bounded curriculum fragment"),
            "UTF-8 byte limit must still reject a synopsis under 1000 characters"
        );
        assert_eq!(checkpoints(), retained);
        c.revision
    } else {
        let completed = resumed.unwrap_or_else(|e| {
            panic!("compact outline metadata prompt must permit explicit resume: {e:#}")
        });
        assert!(engine.plan_get(&c.id).unwrap().analysis_complete);
        assert!(completed.active_approval_id.is_none());
        assert_eq!(checkpoints().len(), 3);
        assert!(checkpoints().contains(&retained[0]));
        completed.revision
    };
    let costs = runtime.store.costs_get(&c.id, revision).unwrap();
    assert_eq!(costs.len(), if unicode_oversize { 3 } else { 4 });
    assert!(costs.contains(&failed), "failed response remains charged");
    assert!(costs.iter().all(|e| e.state == CostState::Known));
    assert_eq!(
        costs
            .iter()
            .filter(|e| e.task_key == "summary_roles_v1_0")
            .count(),
        1,
        "summary must not redispatch"
    );
    assert!(costs.iter().any(|e| e.task_key == "plan_roles_v1_0"
        && e.attempt == 2
        && e.request_id != failed.request_id));
    assert_eq!(
        runtime.store.cost_summary(&c.id).unwrap().known_micros,
        costs.len() as i64 * 16
    );
    assert_eq!(runtime.store.cost_summary(&c.id).unwrap().unknown_count, 0);
}

#[tokio::test]
async fn compact_outline_prompt_resumes_accounted_oversized_synopsis() {
    run(false).await;
}

#[tokio::test]
async fn synopsis_hard_limit_remains_utf8_bytes_not_characters() {
    run(true).await;
}
