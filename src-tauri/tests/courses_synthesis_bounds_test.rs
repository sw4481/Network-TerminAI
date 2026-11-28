#![cfg(unix)]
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
#[tokio::test]
async fn long_late_lesson_inventory_finishes_and_replays_without_repayment() {
    for count in [100usize, 500] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let rt = CourseRuntime::open(
            Arc::new(Mutex::new(
                ccie_terminal_lib::db::open_and_migrate(&path).unwrap(),
            )),
            &path,
        )
        .unwrap();
        let c = rt
            .store
            .create(
                "Long inventory",
                Intake {
                    baseline: "new".into(),
                    goals: "all".into(),
                    study_minutes: 30,
                    mode: CoverageMode::Full,
                    generate_videos: false,
                },
            )
            .unwrap();
        let batches = count.div_ceil(16);
        rt.store
            .attach_source(
                &c.id,
                c.revision,
                SourceDraft {
                    title: "All topics".into(),
                    kind: SourceKind::Txt,
                    origin: SourceOrigin::Local {
                        display_name: "book.txt".into(),
                    },
                    sha256: "a".repeat(64),
                    bytes: 1000,
                    extractor_version: "fixture".into(),
                    warnings: vec![],
                },
                (0..batches * 8)
                    .map(|n| SourceSection {
                        ordinal: n as u32,
                        locator: Locator::Lines {
                            start: n as u32 + 1,
                            end: n as u32 + 1,
                        },
                        status: SectionStatus::Ready,
                        text: format!("Topic {n}"),
                    })
                    .collect(),
            )
            .unwrap();
        let c = rt.store.get(&c.id).unwrap();
        let d = rt
            .store
            .analysis_disclosure(&c.id, c.revision, public_provider(&config()).unwrap())
            .unwrap();
        let grant = rt
            .store
            .save_analysis_grant(
                &d,
                AnalysisAuthorization {
                    source_fingerprint: d.source_fingerprint.clone(),
                    provider_fingerprint: d.provider.config_fingerprint.clone(),
                    budget: Budget {
                        currency: "USD".into(),
                        limit_micros: 1_000_000_000,
                    },
                    accept_unknown_pricing: true,
                    allow_external_processing: true,
                    pricing: PricingPolicy::Metered {
                        currency: "USD".into(),
                        input_micros_per_million: 1_000_000,
                        output_micros_per_million: 1_000_000,
                        provenance: "local fixture".into(),
                    },
                },
            )
            .unwrap();
        let script = format!("COUNT={count}\n")
            + r#"
import json,sys
r=json.loads(sys.stdin.readline());p=r['inference']['prompt'];key=r['task_id']; data=json.loads(p.split('DATA:\n',1)[1])
assert len(p.encode())<=40000
if key.startswith('summary_'):
 c={'grounding_contract':'source_roles_v1','summaries':[{'evidence_id':i,'summary':t,'issues':[],'role':'substantive'} for i,t in data]}
elif key.startswith('plan_'):
 n=int(key.rsplit('_',1)[1]); size=min(16,COUNT-n*16)
 c={'lessons':[{'title':('Late topic '+str(n*16+i)+' '+'長"\\'*(60 if COUNT==100 else 0)),'objectives':['Understand '+('all details '* (40 if COUNT==100 else 2))],'prerequisites':[],'study_minutes':10,'evidence_ids':([s['evidence_id'] for s in data] if i==0 else [data[i%len(data)]['evidence_id']]),'video_rationale':None,'video_seconds':None} for i in range(size)],'synopsis':'Topics '+str(n*16)+' through '+str(n*16+size-1)+'\x00'*950}
elif key.startswith('consolidate_'): c={'summary':'All late topics'+'\x00'*1980}
else:
 assert len(data['lessons'])==COUNT
 c={'title':'Bounded course','lesson_order':(['invented'] if r['attempt']==1 else [l['id'] for l in data['lessons']][::-1]),'conflicts':[]}
if r.get('curriculum') and key.startswith('plan_'):
 c['coverage']={i:[n for n,l in enumerate(c['lessons']) if i in l['evidence_ids']] for i in r['curriculum']['evidence_ids']}
 c['coverage_contract']='source_anchors_v1'
 for l in c['lessons']:
  l['primary_evidence_id']=l['evidence_ids'][0]; del l['evidence_ids']
print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=key,attempt=r['attempt'],type='completed',result={'content':json.dumps(c),'usage':{'input_tokens':12,'output_tokens':4,'provider_request_id':key},'finish_reason':'stop'})))
"#;
        let worker =
            WorkerSupervisor::trusted_script(PathBuf::from("/usr/bin/python3"), script).unwrap();
        let engine = CourseEngine::new(&rt);
        assert!(
            engine
                .analyze_all(
                    &c.id,
                    &grant,
                    || Ok(config()),
                    &worker,
                    ProbeCancellation::new()
                )
                .await
                .is_err(),
            "fixture synthesis attempt one is invalid"
        );
        let paid_before = rt.store.cost_summary(&c.id).unwrap().known_micros;
        let result = engine
            .analyze_all(
                &c.id,
                &grant,
                || Ok(config()),
                &worker,
                ProbeCancellation::new(),
            )
            .await;
        assert_eq!(
            rt.store.cost_summary(&c.id).unwrap().known_micros - paid_before,
            16,
            "only invalid synthesis is retried; paid fragments must replay"
        );
        assert!(
            result.is_ok(),
            "{count} valid lessons must fit final synthesis: {result:?}"
        );
        let out = result.unwrap();
        let syllabus: Syllabus = serde_json::from_value(out.plan.unwrap()).unwrap();
        assert_eq!(syllabus.lessons.len(), count);
        assert!(syllabus
            .lessons
            .first()
            .unwrap()
            .title
            .starts_with(&format!("Late topic {} ", count - 1)));
        assert!(serde_json::to_vec(&syllabus).unwrap().len() <= 256 * 1024);
    }
}
