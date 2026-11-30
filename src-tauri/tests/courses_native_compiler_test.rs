#![cfg(unix)]
//! Real Rust coordinator/SQLite/artifact/worker protocol; synthetic provider only.
use ccie_terminal_lib::courses::{engine::*, runtime::CourseRuntime, store::*, worker::*};
use parking_lot::Mutex;
use serde_json::json;
use std::{path::PathBuf, sync::Arc};

fn config() -> ProviderConfig {
    ProviderConfig {
        provider: "vllm".into(),
        model: "fixture".into(),
        api_key: None,
        base_url: Some("http://localhost:8000/v1".into()),
    }
}
const SCRIPT: &str = r#"
import hashlib,json,sys
r=json.loads(sys.stdin.readline()); operation=r['operation']; task=r['task_id']
if operation=='compiler_capabilities':
 result={'available':True,'version':'1.7.4'}
elif operation=='compile_block':
 p=r['compiler']; assert p['config']['model']=='fixture'
 assert set(p['plan']['evidence_ids'])==set(p['evidence'])==set(p['source_hashes'])
 assert len(p['evidence'])==2 and any('LATE-SOURCE-END' in text for text in p['evidence'].values())
 for key,text in p['evidence'].items(): assert hashlib.sha256(text.encode()).hexdigest()==p['source_hashes'][key]
 assert len(p['source_content_sha256'])==64 and len(p['assignment_sha256'])==64
 assert p['block_index'] in (0,1,2) and p['max_output_tokens']==1400
 result={'markdown':'Source-based demonstration.\n\nThe retained source supplies the outcome.','usage':{'input_tokens':12,'output_tokens':8,'provider_request_id':None},'finish_reason':'stop','assignment_sha256':p['assignment_sha256'],'compiler_version':'1.7.4'}
else:
 assert operation=='inference'
 p=r['inference']['prompt']
 if task.startswith('summary_'):
  d=json.loads(p.split('DATA:\n',1)[1]); out={'grounding_contract':'source_roles_v1','summaries':[{'evidence_id':i,'summary':'Retained topic','issues':[],'role':'substantive'} for i,t in d]}
 elif task.startswith('plan_'):
  d=json.loads(p.split('DATA:\n',1)[1]); out={'coverage_contract':'source_anchors_v1','coverage':{x['evidence_id']:[0,1] for x in d},'lessons':[{'title':title,'objectives':['Understand retained concepts'],'prerequisites':[],'study_minutes':10,'primary_evidence_id':d[0]['evidence_id'],'video_rationale':None,'video_seconds':None} for title in ['Source ambiguity','Independent lesson']],'synopsis':'Retained concepts'}
 elif task=='course_synthesis_roles_v1':
  d=json.loads(p.split('DATA:\n',1)[1]); out={'title':'Two lessons','lesson_order':[l['id'] for l in d['lessons']],'conflicts':[]}
 else: raise AssertionError('Legacy writer or factual judge must not run during native compilation')
 result={'content':json.dumps(out),'usage':{'input_tokens':12,'output_tokens':8,'provider_request_id':None},'finish_reason':'stop'}
print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=task,attempt=r['attempt'],type='completed',result=result)))
"#;

#[tokio::test]
async fn native_drafts_continue_independently_remain_reviewable_and_resume_without_new_requests() {
    native_scenario("stop", false).await;
}

#[tokio::test]
async fn partial_native_usage_preserves_uncertain_metered_liability_and_explicit_free_policy() {
    for finish in ["transport_unknown", "response_limit"] {
        native_scenario(finish, true).await;
        native_scenario(finish, false).await;
    }
}

async fn native_scenario(finish: &str, metered: bool) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let conn = Arc::new(Mutex::new(
        ccie_terminal_lib::db::open_and_migrate(&path).unwrap(),
    ));
    let runtime = CourseRuntime::open(conn.clone(), &path).unwrap();
    let course = runtime
        .store
        .create(
            "Native drafts",
            Intake {
                baseline: "new".into(),
                goals: "learn".into(),
                study_minutes: 30,
                mode: CoverageMode::Concise,
                generate_videos: false,
            },
        )
        .unwrap();
    let source = runtime
        .store
        .attach_source(
            &course.id,
            course.revision,
            SourceDraft {
                title: "Retained".into(),
                kind: SourceKind::Txt,
                origin: SourceOrigin::Local {
                    display_name: "fixture.txt".into(),
                },
                sha256: "a".repeat(64),
                bytes: 5000,
                extractor_version: "fixture".into(),
                warnings: vec![],
            },
            vec![
                SourceSection {
                    ordinal: 0,
                    locator: Locator::Lines { start: 1, end: 1 },
                    status: SectionStatus::Ready,
                    text: "Early source statement".into(),
                },
                SourceSection {
                    ordinal: 1,
                    locator: Locator::Lines { start: 2, end: 2 },
                    status: SectionStatus::Ready,
                    text: format!("{} LATE-SOURCE-END", "Retained text ".repeat(350)),
                },
            ],
        )
        .unwrap();
    let course = runtime.store.get(&course.id).unwrap();
    let provider = public_provider(&config()).unwrap();
    let disclosure = runtime
        .store
        .analysis_disclosure(&course.id, course.revision, provider.clone())
        .unwrap();
    let pricing = if metered {
        PricingPolicy::Metered {
            currency: "USD".into(),
            input_micros_per_million: 1_000_000,
            output_micros_per_million: 1_000_000,
            provenance: "Synthetic tariff".into(),
        }
    } else {
        PricingPolicy::NoProviderCharge {
            currency: "USD".into(),
            provenance: "Explicit synthetic fixture".into(),
            acknowledged: true,
        }
    };
    let budget = Budget {
        currency: "USD".into(),
        limit_micros: if metered { 10_000_000 } else { 0 },
    };
    let grant = runtime
        .store
        .save_analysis_grant(
            &disclosure,
            AnalysisAuthorization {
                source_fingerprint: disclosure.source_fingerprint.clone(),
                provider_fingerprint: provider.config_fingerprint.clone(),
                budget: budget.clone(),
                pricing: pricing.clone(),
                accept_unknown_pricing: true,
                allow_external_processing: true,
            },
        )
        .unwrap();
    let worker =
        WorkerSupervisor::trusted_script(PathBuf::from("/usr/bin/python3"), SCRIPT.into()).unwrap();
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
        .unwrap();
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
    assert!(approval.source_content_sha256.is_some());
    if finish != "stop" {
        let script = SCRIPT.replace(
            "'finish_reason':'stop','assignment_sha256'",
            &format!("'finish_reason':'{finish}','assignment_sha256'"),
        );
        let partial =
            WorkerSupervisor::trusted_script(PathBuf::from("/usr/bin/python3"), script).unwrap();
        let before = runtime
            .store
            .costs_get(&course.id, saved.revision)
            .unwrap()
            .len();
        assert!(engine
            .generate_compiled(
                &course.id,
                saved.revision,
                &approval.id,
                || Ok(config()),
                &partial,
                ProbeCancellation::new()
            )
            .await
            .is_err());
        let entries = runtime.store.costs_get(&course.id, saved.revision).unwrap();
        assert_eq!(entries.len(), before + 1);
        let entry = entries
            .iter()
            .find(|e| e.approval_id == approval.id)
            .unwrap();
        assert_eq!(
            entry.state,
            if metered {
                CostState::Unknown
            } else {
                CostState::Known
            }
        );
        assert_eq!(entry.actual_micros, if metered { None } else { Some(0) });
        assert_eq!(entry.usage.input_tokens, Some(12));
        assert_eq!(entry.usage.output_tokens, Some(8));
        assert!(entry.usage.provider_request_id.is_none());
        assert!(engine
            .generate_compiled(
                &course.id,
                saved.revision,
                &approval.id,
                || Ok(config()),
                &worker,
                ProbeCancellation::new()
            )
            .await
            .is_err());
        assert_eq!(
            runtime
                .store
                .costs_get(&course.id, saved.revision)
                .unwrap()
                .len(),
            before + 1
        );
        return;
    }
    let before = runtime
        .store
        .costs_get(&course.id, saved.revision)
        .unwrap()
        .len();
    let unsupported = engine
        .generate_compiled(
            &course.id,
            saved.revision,
            &approval.id,
            || {
                Ok(ProviderConfig {
                    provider: "anthropic".into(),
                    model: "offline-model".into(),
                    api_key: Some("synthetic-only".into()),
                    base_url: None,
                })
            },
            &worker,
            ProbeCancellation::new(),
        )
        .await
        .unwrap_err();
    assert!(unsupported
        .to_string()
        .contains("OpenAI-compatible saved provider"));
    assert_eq!(
        runtime
            .store
            .costs_get(&course.id, saved.revision)
            .unwrap()
            .len(),
        before
    );
    // A legacy approval decodes unchanged, but cannot authorize new native writes.
    let current_body = serde_json::to_value(&approval).unwrap();
    let mut legacy_body = current_body.clone();
    legacy_body
        .as_object_mut()
        .unwrap()
        .remove("source_content_sha256");
    conn.lock()
        .execute(
            "UPDATE course_approvals SET body=?2 WHERE id=?1",
            rusqlite::params![approval.id, legacy_body.to_string()],
        )
        .unwrap();
    let error = engine
        .generate_compiled(
            &course.id,
            saved.revision,
            &approval.id,
            || Ok(config()),
            &worker,
            ProbeCancellation::new(),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("new explicit content-bound"));
    assert_eq!(
        runtime
            .store
            .costs_get(&course.id, saved.revision)
            .unwrap()
            .len(),
        before
    );
    conn.lock()
        .execute(
            "UPDATE course_approvals SET body=?2 WHERE id=?1",
            rusqlite::params![approval.id, current_body.to_string()],
        )
        .unwrap();
    // Stop after the first paid block, before the next request is reserved.
    assert!(engine
        .generate_compiled(
            &course.id,
            saved.revision,
            &approval.id,
            || {
                if runtime
                    .store
                    .costs_get(&course.id, saved.revision)?
                    .iter()
                    .any(|e| e.approval_id == approval.id && e.state == CostState::Known)
                {
                    anyhow::bail!("synthetic technical stop");
                }
                Ok(config())
            },
            &worker,
            ProbeCancellation::new()
        )
        .await
        .is_err());
    let old_approval = serde_json::to_value(&approval).unwrap();
    let paid = runtime.store.costs_get(&course.id, saved.revision).unwrap();
    assert_eq!(paid.len(), before + 1);
    let syllabus: Syllabus = serde_json::from_value(approval.plan.clone()).unwrap();
    let key = compiler_task_key(&syllabus.lessons[0].id, 0);
    let original = runtime
        .store
        .completed_binding_at(&course.id, saved.revision, &key)
        .unwrap();
    let approval = engine
        .plan_approve(
            &course.id,
            saved.revision,
            &saved.fingerprint,
            &provider.config_fingerprint,
            Budget {
                currency: "USD".into(),
                limit_micros: 1,
            },
            runtime.store.production_pricing(&approval.id).unwrap(),
        )
        .unwrap();
    let saved = runtime.store.get(&course.id).unwrap();
    let body: String = conn
        .lock()
        .query_row(
            "SELECT body FROM course_tasks WHERE course_id=?1 AND revision=?2 AND task_key=?3",
            rusqlite::params![course.id, saved.revision, key],
            |r| r.get(0),
        )
        .unwrap();
    let mut tampered: serde_json::Value = serde_json::from_str(&body).unwrap();
    tampered["checkpoint"]["copied_from"]["revision"] = json!(saved.revision);
    conn.lock()
        .execute(
            "UPDATE course_tasks SET body=?4 WHERE course_id=?1 AND revision=?2 AND task_key=?3",
            rusqlite::params![course.id, saved.revision, key, tampered.to_string()],
        )
        .unwrap();
    assert!(engine
        .generate_compiled(
            &course.id,
            saved.revision,
            &approval.id,
            || Ok(config()),
            &worker,
            ProbeCancellation::new()
        )
        .await
        .is_err());
    assert_eq!(
        runtime
            .store
            .costs_get(&course.id, saved.revision)
            .unwrap()
            .len(),
        paid.len()
    );
    conn.lock()
        .execute(
            "UPDATE course_tasks SET body=?4 WHERE course_id=?1 AND revision=?2 AND task_key=?3",
            rusqlite::params![course.id, saved.revision, key, body],
        )
        .unwrap();
    let original_approval_body: String = conn
        .lock()
        .query_row(
            "SELECT body FROM course_approvals WHERE id=?1",
            [&original.task.approval_id],
            |r| r.get(0),
        )
        .unwrap();
    for (offset, field) in ["source", "plan", "provider"].into_iter().enumerate() {
        let current = runtime.store.get(&course.id).unwrap();
        let approval = engine
            .plan_approve(
                &course.id,
                current.revision,
                &current.fingerprint,
                &provider.config_fingerprint,
                Budget {
                    currency: "USD".into(),
                    limit_micros: 3 + offset as i64,
                },
                runtime
                    .store
                    .production_pricing(current.active_approval_id.as_deref().unwrap())
                    .unwrap(),
            )
            .unwrap();
        let saved = runtime.store.get(&course.id).unwrap();
        let mut changed = old_approval.clone();
        match field {
            "source" => changed["source_content_sha256"] = json!("f".repeat(64)),
            "plan" => changed["plan"]["lessons"][0]["title"] = json!("Different assignment"),
            _ => changed["plan"]["provider"]["model"] = json!("Different provider"),
        }
        conn.lock()
            .execute(
                "UPDATE course_approvals SET body=?2 WHERE id=?1",
                rusqlite::params![original.task.approval_id, changed.to_string()],
            )
            .unwrap();
        let rejected = engine
            .generate_compiled(
                &course.id,
                saved.revision,
                &approval.id,
                || Ok(config()),
                &worker,
                ProbeCancellation::new(),
            )
            .await
            .unwrap_err();
        assert!(
            rejected
                .to_string()
                .contains("native replay approval content differs"),
            "{rejected}"
        );
        assert_eq!(
            runtime
                .store
                .costs_get(&course.id, saved.revision)
                .unwrap()
                .len(),
            paid.len()
        );
        conn.lock()
            .execute(
                "UPDATE course_approvals SET body=?2 WHERE id=?1",
                rusqlite::params![original.task.approval_id, original_approval_body],
            )
            .unwrap();
    }
    let saved = runtime.store.get(&course.id).unwrap();
    let approval = runtime
        .store
        .approval(saved.active_approval_id.as_deref().unwrap())
        .unwrap();
    // The failed preflight interrupts unpaid tasks; a fresh explicit budget
    // amendment copies only immutable completed work, including its lineage.
    let approval = engine
        .plan_approve(
            &course.id,
            saved.revision,
            &saved.fingerprint,
            &provider.config_fingerprint,
            Budget {
                currency: "USD".into(),
                limit_micros: 2,
            },
            runtime.store.production_pricing(&approval.id).unwrap(),
        )
        .unwrap();
    let saved = runtime.store.get(&course.id).unwrap();
    assert_eq!(
        serde_json::to_value(runtime.store.approval(&original.task.approval_id).unwrap()).unwrap(),
        old_approval
    );
    assert_eq!(
        runtime
            .store
            .completed_binding_at(&course.id, original.task.revision, &key)
            .unwrap()
            .assets,
        original.assets
    );
    let output = engine
        .generate_compiled(
            &course.id,
            saved.revision,
            &approval.id,
            || Ok(config()),
            &worker,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    let plan: Syllabus = serde_json::from_value(approval.plan.clone()).unwrap();
    assert_eq!(plan.lessons.len(), 2);
    assert_eq!(output.validation.state, ValidationState::NeedsReview);
    assert_eq!(
        output
            .assets
            .iter()
            .filter(|a| a.role == AssetRole::Lesson)
            .count(),
        2
    );
    assert!(plan.lessons.iter().all(|l| output
        .missing_outputs
        .contains(&format!("{}:support_review", l.id))));
    let costs = runtime.store.costs_get(&course.id, saved.revision).unwrap();
    assert_eq!(
        costs.len() - before,
        6,
        "one ledger claim per native block; no verifier request"
    );
    assert!(costs.iter().all(|c| c.state == CostState::Known));
    for old in &paid {
        let retained = costs
            .iter()
            .find(|c| c.request_id == old.request_id)
            .unwrap();
        assert_eq!(
            serde_json::to_value(retained).unwrap(),
            serde_json::to_value(old).unwrap()
        );
    }
    for lesson in &plan.lessons {
        let view = engine
            .lesson_get(&course.id, saved.revision, &lesson.id)
            .unwrap();
        assert_eq!(view.validation.state, ValidationState::NeedsReview);
        assert!(view
            .lesson
            .limitations
            .iter()
            .any(|s| s.contains("unverified draft")));
        assert_eq!(
            runtime
                .store
                .get_task(&course.id, &lesson_task_key(&lesson.id))
                .unwrap()
                .status,
            TaskStatus::Completed
        );
    }
    assert_eq!(runtime.detail(&course.id).unwrap().state, "needs_review");
    drop(runtime);
    let runtime = CourseRuntime::open(
        Arc::new(Mutex::new(
            ccie_terminal_lib::db::open_and_migrate(&path).unwrap(),
        )),
        &path,
    )
    .unwrap();
    let engine = CourseEngine::new(&runtime);
    let replay = engine
        .generate_compiled(
            &course.id,
            saved.revision,
            &approval.id,
            || Ok(config()),
            &worker,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(replay.assets, output.assets);
    assert_eq!(
        runtime
            .store
            .costs_get(&course.id, saved.revision)
            .unwrap()
            .len(),
        costs.len()
    );
    // Text outside the displayed navigation quote changes: structural citations
    // alone would still pass, but the approved content digest must reject it.
    let body: String = conn
        .lock()
        .query_row(
            "SELECT body FROM course_sections WHERE source_id=?1 AND ordinal=1",
            [&source.id],
            |r| r.get(0),
        )
        .unwrap();
    let mut record: serde_json::Value = serde_json::from_str(&body).unwrap();
    record["text"] = json!(format!("{} changed", record["text"].as_str().unwrap()));
    conn.lock()
        .execute(
            "UPDATE course_sections SET body=?2 WHERE source_id=?1 AND ordinal=1",
            rusqlite::params![source.id, record.to_string()],
        )
        .unwrap();
    assert!(engine
        .lesson_get(&course.id, saved.revision, &plan.lessons[0].id)
        .is_err());
    assert!(runtime
        .store
        .verify_content_approval(&course.id, &approval.id)
        .is_err());
    assert!(
        runtime
            .store
            .approve(
                &course.id,
                Budget {
                    currency: "USD".into(),
                    limit_micros: 0
                }
            )
            .is_err(),
        "changed source must not copy previously completed bindings into a fresh approval"
    );
    assert_eq!(
        runtime.store.get(&course.id).unwrap().revision,
        saved.revision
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

#[test]
fn explicit_same_budget_legacy_reapproval_preserves_old_records_and_completed_artifacts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy-db");
    let conn = Arc::new(Mutex::new(
        ccie_terminal_lib::db::open_and_migrate(&path).unwrap(),
    ));
    let runtime = CourseRuntime::open(conn.clone(), &path).unwrap();
    let course = runtime
        .store
        .create(
            "Legacy",
            Intake {
                baseline: "new".into(),
                goals: "learn".into(),
                study_minutes: 1,
                mode: CoverageMode::Concise,
                generate_videos: false,
            },
        )
        .unwrap();
    let plan = json!({"schema_version":1,"title":"Legacy","source_fingerprint":"a".repeat(64),"analysis_manifest":{"sha256":"b".repeat(64),"bytes":10},"coverage":{"sha256":"c".repeat(64),"bytes":10},"lessons":[],"exclusions":[],"conflicts":[],"provider":public_provider(&config()).unwrap(),"production_estimate":{"currency":null,"estimated_micros":null,"maximum_micros":null,"basis":"fixture","known":false},"prompt_version":"1"});
    let course = runtime
        .store
        .save_plan(&course.id, course.intake.clone(), plan)
        .unwrap();
    let budget = Budget {
        currency: "USD".into(),
        limit_micros: 0,
    };
    let old = runtime.store.approve(&course.id, budget.clone()).unwrap();
    let reference = CourseEngine::new(&runtime)
        .publish_json(&json!({"historical":"unchanged"}))
        .unwrap();
    let task = runtime
        .store
        .begin_task(&course.id, &old.id, "legacy_text", TaskKind::Text)
        .unwrap();
    runtime
        .store
        .complete_with_assets(
            &course.id,
            &old.id,
            &task.key,
            task.attempt,
            &[TaskAsset {
                name: "lesson".into(),
                sha256: reference.sha256.clone(),
                bytes: reference.bytes,
            }],
        )
        .unwrap();
    let original = runtime
        .store
        .completed_binding_at(&course.id, old.revision, &task.key)
        .unwrap();
    runtime
        .store
        .save_reading_progress(
            &course.id,
            old.revision,
            ManualProgress {
                revision: old.revision,
                last_lesson_id: None,
                position: 0.4,
                completed_lesson_ids: vec![],
            },
        )
        .unwrap();
    let mut legacy = serde_json::to_value(&old).unwrap();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("source_content_sha256");
    let legacy_body = legacy.to_string();
    conn.lock()
        .execute(
            "UPDATE course_approvals SET body=?2 WHERE id=?1",
            rusqlite::params![old.id, legacy_body],
        )
        .unwrap();
    assert!(runtime
        .store
        .verify_content_approval(&course.id, &old.id)
        .is_err());
    let renewed = runtime.store.approve(&course.id, budget.clone()).unwrap();
    assert_eq!(renewed.revision, old.revision + 1);
    assert_ne!(renewed.id, old.id);
    assert!(renewed.source_content_sha256.is_some());
    assert!(runtime
        .store
        .verify_content_approval(&course.id, &renewed.id)
        .is_ok());
    let unchanged: String = conn
        .lock()
        .query_row(
            "SELECT body FROM course_approvals WHERE id=?1",
            [&old.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(unchanged, legacy_body);
    assert_eq!(
        runtime
            .store
            .completed_binding_at(&course.id, old.revision, &task.key)
            .unwrap()
            .assets,
        original.assets
    );
    assert_eq!(
        runtime
            .store
            .completed_binding_at(&course.id, renewed.revision, &task.key)
            .unwrap()
            .assets,
        original.assets
    );
    assert_eq!(
        runtime.store.reading_progress(&course.id).unwrap().position,
        0.4
    );
    assert_eq!(
        runtime.store.reading_progress(&course.id).unwrap().revision,
        renewed.revision
    );
    assert_eq!(
        runtime
            .store
            .approve(&course.id, budget.clone())
            .unwrap()
            .id,
        renewed.id,
        "bound reapproval remains idempotent"
    );
    // A supported plan edit creates a new scope and cannot carry old bindings.
    runtime
        .store
        .save_plan(
            &course.id,
            course.intake.clone(),
            json!({"lessons":[],"title":"Changed plan"}),
        )
        .unwrap();
    let changed = runtime.store.approve(&course.id, budget).unwrap();
    assert!(runtime
        .store
        .completed_binding_at(&course.id, changed.revision, &task.key)
        .is_err());
    assert!(runtime
        .store
        .completed_binding_at(&course.id, old.revision, &task.key)
        .is_ok());
}

#[test]
fn legacy_approval_json_keeps_its_shape_and_requires_explicit_content_approval() {
    let legacy = json!({"id":"approval","course_id":"course","revision":1,"intake":{"baseline":"new","goals":"learn","study_minutes":1,"mode":"concise","generate_videos":false},"plan":{},"fingerprint":"a".repeat(64),"budget":{"currency":"USD","limit_micros":0}});
    let approval: Approval = serde_json::from_value(legacy.clone()).unwrap();
    assert!(approval.source_content_sha256.is_none());
    assert_eq!(serde_json::to_value(approval).unwrap(), legacy);
}
