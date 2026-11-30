#![cfg(unix)]
//! Real isolated protocol and ledger; matrix assignments come only from model output.
use ccie_terminal_lib::courses::{engine::*, runtime::CourseRuntime, store::*, worker::*};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc};

fn config(provider: &str) -> ProviderConfig {
    ProviderConfig {
        provider: provider.into(),
        model: "fixture".into(),
        api_key: None,
        base_url: Some("http://localhost:8000/v1".into()),
    }
}
fn worker(case: &str) -> WorkerSupervisor {
    let script = r#"
import json,sys
r=json.loads(sys.stdin.readline()); p=r['inference']['prompt']; key=r['task_id']
data=json.loads(p.split('DATA:\n',1)[1]); local=r['inference']['config']['provider']=='vllm'
if key.startswith('summary_'):
 assert r.get('curriculum')==({'summary_evidence_ids':[i for i,t in data]} if local else None)
 c={'grounding_contract':'source_roles_v1','summaries':[{'evidence_id':i,'summary':t,'issues':[],'role':'substantive'} for i,t in data]}
elif key.startswith('plan_'):
 ids=[s['evidence_id'] for s in data]
 lessons=[{'title':'Topic '+str(n),'objectives':['Understand'],'prerequisites':[],'study_minutes':10,'video_rationale':None,'video_seconds':None} for n in range(8)]
 if not local:
  assert 'curriculum' not in r and 'thinking' not in r['inference']
  assert '40–60 words' in p and '<=500 UTF-8 bytes' in p
  for n,l in enumerate(lessons): l['evidence_ids']=[ids[n]]
  c={'lessons':lessons,'synopsis':'Compact topic index'}
 else:
  # Pre-fix sends no context, so emit a complete but contract-invalid receipt.
  context=r.get('curriculum')
  if context is None or (CASE=='invalid_finish' and r['attempt']==1):
   print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=key,attempt=r['attempt'],type='completed',result={'content':'','usage':{'input_tokens':12,'output_tokens':4,'provider_request_id':str(len(p.encode('utf-8')))},'finish_reason':'curriculum_contract_invalid'}))); sys.exit(0)
  assert context=={'evidence_ids':ids,'videos_enabled':CASE=='videos'}
  assert r['inference']['thinking'] is False
  assert 'coverage' in p and 'zero-based' in p
  assert '20–35 words' in p and '<=200 UTF-8 bytes' in p and 'hard limit 1000 UTF-8 bytes' in p
  # Reverse assignment proves Rust inverts model decisions, not input positions.
  coverage={i:[7-n] for n,i in enumerate(ids)}
  for n,l in enumerate(lessons): l['primary_evidence_id']=ids[7-n]
  c={'lessons':lessons,'synopsis':'Compact topic index','coverage':coverage,'coverage_contract':'source_anchors_v1'}
  if CASE=='primary_only':
   coverage[ids[0]]=[0]
   for n,l in enumerate(lessons): l['primary_evidence_id']=ids[(n+2)%8]
  if r['attempt']==1:
   if CASE=='missing': del coverage[ids[-1]]
   elif CASE=='foreign': coverage['foreign']=[0]
   elif CASE=='empty': coverage[ids[0]]=[]
   elif CASE=='duplicate': coverage[ids[0]]=[7,7]
   elif CASE=='range': coverage[ids[0]]=[8]
   elif CASE=='negative': coverage[ids[0]]=[-1]
   elif CASE=='unassigned':
    coverage[ids[0]]=[0]; del lessons[7]['primary_evidence_id']
   elif CASE=='missing_primary': del lessons[0]['primary_evidence_id']
   elif CASE=='foreign_primary': lessons[0]['primary_evidence_id']='foreign'
   elif CASE=='unknown_version': c['coverage_contract']='unknown'
   elif CASE=='missing_version': del c['coverage_contract']
   elif CASE=='mixed': lessons[0]['evidence_ids']=[ids[0]]
   elif CASE=='null_coverage': c['coverage']=None
   elif CASE=='emoji':
    c['synopsis']='😀'*240
    assert len(c['synopsis'].encode('utf-8'))==960
   elif CASE=='unicode': c['synopsis']='界'*334
   elif CASE=='unknown': c['extra']='not allowed'
   elif CASE=='fresh_legacy':
    del c['coverage']; del c['coverage_contract']
    for n,l in enumerate(lessons):
     del l['primary_evidence_id']; l['evidence_ids']=[ids[7-n]]
else:
 if local:
  assert r.get('curriculum')=={'lesson_ids':[l['id'] for l in data['lessons']]}
  assert r['inference']['thinking'] is False
 else:
  assert 'curriculum' not in r
 if CASE.startswith('legacy') and r['attempt']==1:
  content=''; finish='length'
  print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=key,attempt=r['attempt'],type='completed',result={'content':content,'usage':{'input_tokens':12,'output_tokens':4,'provider_request_id':str(len(p.encode('utf-8')))},'finish_reason':finish}))); sys.exit(0)
 c={'title':'Recovered','lesson_order':[l['id'] for l in data['lessons']],'conflicts':[]}
 if CASE=='global_valid': c['lesson_order'].reverse()
 if r['attempt']==1:
  if CASE=='global_duplicate': c['lesson_order'][-1]=c['lesson_order'][0]
  elif CASE in ('global_missing','global_cache'): c['lesson_order'].pop()
  elif CASE=='global_foreign': c['lesson_order'][-1]='foreign'
print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=key,attempt=r['attempt'],type='completed',result={'content':json.dumps(c),'usage':{'input_tokens':12,'output_tokens':4,'provider_request_id':str(len(p.encode('utf-8')))},'finish_reason':'stop'})))
"#;
    WorkerSupervisor::trusted_script(
        PathBuf::from("/usr/bin/python3"),
        format!("CASE={case:?}\n{script}"),
    )
    .unwrap()
}

async fn run(case: &str, provider: &str) {
    let invalid_cache = matches!(case, "legacy_invalid_matrix" | "legacy_orphan_primary");
    let synthesis_failure = case.starts_with("legacy") || case.starts_with("global_");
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
                generate_videos: case == "videos",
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
                    provenance: "Local fixture".into(),
                },
            },
        )
        .unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    let checkpoints = || -> Vec<(String, String)> {
        conn.prepare("SELECT task_key,body FROM course_analysis_checkpoints WHERE grant_id=?1 ORDER BY task_key").unwrap().query_map([&grant.id],|r|Ok((r.get(0)?,r.get(1)?))).unwrap().collect::<rusqlite::Result<_>>().unwrap()
    };
    let engine = CourseEngine::new(&runtime);
    let w = worker(case);
    let first = engine
        .analyze_all(
            &c.id,
            &grant,
            || Ok(config(provider)),
            &w,
            ProbeCancellation::new(),
        )
        .await;
    let mut retained = vec![];
    let mut failed = None;
    let completed = if !matches!(
        case,
        "valid" | "non_vllm" | "videos" | "emoji" | "primary_only" | "global_valid"
    ) {
        assert!(first.is_err(), "invalid matrix must not complete: {case}");
        if matches!(case, "invalid_finish" | "fresh_legacy" | "null_coverage") {
            assert!(format!("{:#}", first.unwrap_err())
                .contains("provider curriculum contract invalid; resume explicitly to retry"));
        }
        if case.starts_with("legacy") {
            // Simulate a valid immutable checkpoint written before matrix support.
            // The original settled ledger entry is deliberately left untouched.
            let source = runtime
                .store
                .revision_sources(&c.id, c.revision)
                .unwrap()
                .remove(0);
            let lessons: Vec<_> = (0..8)
                .map(|n| {
                    serde_json::json!({
                        "title":format!("Topic {n}"),"objectives":["Understand"],"prerequisites":[],
                        "study_minutes":10,"evidence_ids":[source.evidence_id(7-n)],
                        "video_rationale":null,"video_seconds":null
                    })
                })
                .collect();
            let mut body = serde_json::json!({"lessons":lessons,"synopsis":"Compact topic index"});
            if case != "legacy" {
                let coverage: serde_json::Map<String, serde_json::Value> = (0..8)
                    .map(|n| {
                        (
                            source.evidence_id(n),
                            serde_json::json!([if case == "legacy_invalid_matrix" && n == 0 {
                                0
                            } else {
                                7 - n
                            }]),
                        )
                    })
                    .collect();
                body["coverage"] = serde_json::Value::Object(coverage);
                for lesson in body["lessons"].as_array_mut().unwrap() {
                    lesson.as_object_mut().unwrap().remove("evidence_ids");
                }
                if case == "legacy_orphan_primary" {
                    body["lessons"][0]["primary_evidence_id"] =
                        serde_json::json!(source.evidence_id(0));
                }
            }
            let receipt = serde_json::to_vec(&serde_json::json!({
                "content":serde_json::to_string(&body).unwrap(),
                "usage":{"input_tokens":12,"output_tokens":4,"provider_request_id":"legacy"},"finish_reason":"stop"
            })).unwrap();
            let file = dir.path().join("legacy-receipt");
            std::fs::write(&file, &receipt).unwrap();
            let hash = format!("{:x}", Sha256::digest(&receipt));
            let artifact = runtime
                .assets
                .publish(
                    std::fs::File::open(file).unwrap(),
                    receipt.len() as u64,
                    &hash,
                )
                .unwrap();
            let reference = serde_json::to_string(&ArtifactRef {
                sha256: artifact.sha256,
                bytes: artifact.bytes,
            })
            .unwrap();
            assert_eq!(conn.execute("UPDATE course_analysis_checkpoints SET body=?1 WHERE grant_id=?2 AND task_key='plan_roles_v1_0'", rusqlite::params![reference,grant.id]).unwrap(),1);
        }
        if case == "global_cache" {
            // Existing canonical synthesis checkpoints need neither schema re-dispatch nor new charges.
            let body = serde_json::json!({"title":"Recovered","lesson_order":(0..8).map(|n|format!("part_0_{n}")).collect::<Vec<_>>(),"conflicts":[]});
            let receipt = serde_json::to_vec(&serde_json::json!({"content":serde_json::to_string(&body).unwrap(),
                "usage":{"input_tokens":12,"output_tokens":4,"provider_request_id":"legacy"},"finish_reason":"stop"})).unwrap();
            let file = dir.path().join("legacy-synthesis");
            std::fs::write(&file, &receipt).unwrap();
            let hash = format!("{:x}", Sha256::digest(&receipt));
            let artifact = runtime
                .assets
                .publish(
                    std::fs::File::open(file).unwrap(),
                    receipt.len() as u64,
                    &hash,
                )
                .unwrap();
            let reference = serde_json::to_string(&ArtifactRef {
                sha256: artifact.sha256,
                bytes: artifact.bytes,
            })
            .unwrap();
            conn.execute(
                "INSERT INTO course_analysis_checkpoints VALUES (?1,'course_synthesis_roles_v1',?2)",
                rusqlite::params![grant.id, reference],
            )
            .unwrap();
        }
        retained = checkpoints();
        assert_eq!(
            retained.len(),
            if case == "global_cache" {
                3
            } else if synthesis_failure {
                2
            } else {
                1
            }
        );
        let costs = runtime.store.costs_get(&c.id, c.revision).unwrap();
        assert_eq!(
            costs.len(),
            if synthesis_failure { 3 } else { 2 },
            "no implicit retry"
        );
        assert!(costs.iter().all(|e| e.state == CostState::Known));
        failed = Some(
            costs
                .iter()
                .find(|e| {
                    e.task_key
                        == if synthesis_failure {
                            "course_synthesis_roles_v1"
                        } else {
                            "plan_roles_v1_0"
                        }
                })
                .unwrap()
                .clone(),
        );
        engine
            .analyze_all(
                &c.id,
                &grant,
                || Ok(config(provider)),
                &w,
                ProbeCancellation::new(),
            )
            .await
            .unwrap_or_else(|e| panic!("{case} explicit resume failed: {e:#}"))
    } else {
        first.unwrap_or_else(|e| panic!("{case} valid coverage matrix must complete: {e:#}"))
    };
    let view = engine.plan_get(&c.id).unwrap();
    assert!(view.analysis_complete);
    let plan = view.syllabus.unwrap();
    assert_eq!(plan.lessons.len(), 8);
    assert!(completed.active_approval_id.is_none());
    // Evidence IDs were canonical source IDs, assigned in reverse by the worker.
    let source = runtime
        .store
        .revision_sources(&c.id, c.revision)
        .unwrap()
        .remove(0);
    if case == "global_valid" {
        assert_eq!(
            plan.lessons
                .iter()
                .map(|lesson| lesson.id.clone())
                .collect::<Vec<_>>(),
            (0..8)
                .rev()
                .map(|n| format!("part_0_{n}"))
                .collect::<Vec<_>>(),
            "model ordering must be preserved"
        );
    }
    for lesson in &plan.lessons {
        let n: usize = lesson.id.rsplit('_').next().unwrap().parse().unwrap();
        let expected = if case == "primary_only" {
            let mut ids = vec![source.evidence_id(((n + 2) % 8) as u32)];
            for ordinal in 0..8 {
                let target = if ordinal == 0 { 0 } else { 7 - ordinal };
                let id = source.evidence_id(ordinal as u32);
                if target == n && !ids.contains(&id) {
                    ids.push(id);
                }
            }
            ids
        } else {
            vec![source.evidence_id(if provider == "vllm" {
                7 - n as u32
            } else {
                n as u32
            })]
        };
        assert_eq!(
            lesson.evidence_ids, expected,
            "only explicit positive model edges may be unioned"
        );
    }
    let costs = runtime.store.costs_get(&c.id, completed.revision).unwrap();
    for checkpoint in retained {
        if invalid_cache && checkpoint.0 == "plan_roles_v1_0" {
            assert!(
                !checkpoints().contains(&checkpoint),
                "invalid old matrix must not be replayed"
            );
            assert_eq!(
                costs
                    .iter()
                    .filter(|entry| entry.task_key == "plan_roles_v1_0")
                    .count(),
                2
            );
            continue;
        }
        assert!(checkpoints().contains(&checkpoint));
        assert_eq!(
            costs.iter().filter(|e| e.task_key == checkpoint.0).count(),
            1,
            "validated checkpoint redispatched"
        );
    }
    assert_eq!(
        costs
            .iter()
            .filter(|e| e.task_key == "summary_roles_v1_0")
            .count(),
        1
    );
    assert!(costs.iter().all(|e| e.state == CostState::Known));
    for entry in &costs {
        let prompt_bytes: i64 = entry
            .usage
            .provider_request_id
            .as_ref()
            .unwrap()
            .parse()
            .unwrap();
        let schema_bytes = if provider == "vllm"
            && matches!(
                entry.task_key.as_str(),
                "summary_roles_v1_0" | "plan_roles_v1_0" | "course_synthesis_roles_v1"
            ) {
            16_384
        } else {
            0
        };
        assert_eq!(
            entry.max_micros,
            prompt_bytes + 2048 + schema_bytes + 16_384,
            "schema overhead reserved only for structured vLLM calls; output cap remains unchanged"
        );
    }
    if let Some(failed) = failed {
        assert!(costs.contains(&failed));
        assert_eq!(
            costs.len(),
            if case == "global_cache" {
                3
            } else if invalid_cache {
                5
            } else {
                4
            }
        );
        assert_eq!(
            runtime.store.cost_summary(&c.id).unwrap().known_micros,
            costs.len() as i64 * 16
        );
    }
}

#[tokio::test]
async fn matrix_assignments_are_inverted_and_invalid_matrices_resume_accounted() {
    for case in [
        "global_valid",
        "global_duplicate",
        "global_missing",
        "global_foreign",
        "global_cache",
        "primary_only",
        "missing_primary",
        "foreign_primary",
        "unknown_version",
        "missing_version",
        "valid",
        "fresh_legacy",
        "videos",
        "emoji",
        "missing",
        "foreign",
        "empty",
        "duplicate",
        "range",
        "negative",
        "unassigned",
        "mixed",
        "null_coverage",
        "unicode",
        "unknown",
        "legacy",
        "legacy_matrix",
        "legacy_invalid_matrix",
        "legacy_orphan_primary",
        "invalid_finish",
    ] {
        run(case, "vllm").await;
    }
}
#[tokio::test]
async fn non_vllm_plan_keeps_legacy_wire_and_coverage() {
    run("non_vllm", "ollama").await;
}
