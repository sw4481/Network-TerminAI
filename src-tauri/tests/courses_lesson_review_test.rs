#![cfg(unix)]
//! Public review/readiness/export lifecycle. All generation is a local fixture.
use ccie_terminal_lib::courses::{engine::*, runtime::CourseRuntime, store::*, worker::*};
use parking_lot::Mutex;
use serde_json::json;
use std::{path::PathBuf, sync::Arc};
const SCRIPT: &str = r#"
import json,sys
r=json.loads(sys.stdin.readline()); op=r['operation']; key=r['task_id']
if op=='compiler_capabilities': result={'available':True,'version':'1.7.4'}
elif op=='compile_block':
 p=r['compiler'];result={'markdown':'Read the retained labels.\n\nTwo labels are listed.','usage':{'input_tokens':12,'output_tokens':8,'provider_request_id':None},'finish_reason':'stop','assignment_sha256':p['assignment_sha256'],'compiler_version':'1.7.4'}
else:
 p=r['inference']['prompt']
 if key.startswith('summary_'):
  d=json.loads(p.split('DATA:\n',1)[1]);o={'grounding_contract':'source_roles_v1','summaries':[{'evidence_id':i,'summary':'Two retained labels','issues':[],'role':'substantive'} for i,t in d]}
 elif key.startswith('plan_'):
  d=json.loads(p.split('DATA:\n',1)[1]);o={'coverage_contract':'source_anchors_v1','coverage':{v['evidence_id']:[0,1] for v in d},'lessons':[{'title':title,'objectives':['Read the retained labels'],'prerequisites':[],'study_minutes':10,'primary_evidence_id':d[0]['evidence_id'],'video_rationale':None,'video_seconds':None} for title in ['First lesson','Second lesson']],'synopsis':'Retained labels'}
 elif key=='course_synthesis_roles_v1':
  d=json.loads(p.split('DATA:\n',1)[1]);o={'title':'Labels','lesson_order':[l['id'] for l in d['lessons']],'conflicts':[]}
 else: raise AssertionError('No writing judge should run')
 result={'content':json.dumps(o),'usage':{'input_tokens':12,'output_tokens':8,'provider_request_id':None},'finish_reason':'stop'}
print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=key,attempt=r['attempt'],type='completed',result=result)))
"#;
fn config() -> ProviderConfig {
    ProviderConfig {
        provider: "vllm".into(),
        model: "fixture".into(),
        api_key: None,
        base_url: Some("http://localhost:8000/v1".into()),
    }
}
fn decision(
    engine: &CourseEngine<'_>,
    id: &str,
    revision: i64,
    lesson: &str,
    decision: ReviewDecision,
    note: &str,
) -> ReviewRequest {
    let view = engine.lesson_get(id, revision, lesson).unwrap();
    ReviewRequest {
        target: view.review_target.unwrap(),
        expected_review_id: view.review.map(|r| r.id),
        decision,
        note: note.into(),
        acknowledge_source_review: true,
    }
}
#[tokio::test]
async fn explicit_reviews_control_ready_export_revocation_and_stale_actions_without_inference() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let conn = Arc::new(Mutex::new(
        ccie_terminal_lib::db::open_and_migrate(&path).unwrap(),
    ));
    let rt = CourseRuntime::open(conn.clone(), &path).unwrap();
    let c = rt
        .store
        .create(
            "Review fixture",
            Intake {
                baseline: "new".into(),
                goals: "learn".into(),
                study_minutes: 20,
                mode: CoverageMode::Concise,
                generate_videos: false,
            },
        )
        .unwrap();
    let source = rt
        .store
        .attach_source(
            &c.id,
            c.revision,
            SourceDraft {
                title: "Labels".into(),
                kind: SourceKind::Txt,
                origin: SourceOrigin::Local {
                    display_name: "labels.txt".into(),
                },
                sha256: "a".repeat(64),
                bytes: 19,
                extractor_version: "fixture".into(),
                warnings: vec![],
            },
            vec![SourceSection {
                ordinal: 0,
                locator: Locator::Lines { start: 1, end: 1 },
                status: SectionStatus::Ready,
                text: "Two labels: U1, U2.".into(),
            }],
        )
        .unwrap();
    let c = rt.store.get(&c.id).unwrap();
    let provider = public_provider(&config()).unwrap();
    let disclosure = rt
        .store
        .analysis_disclosure(&c.id, c.revision, provider.clone())
        .unwrap();
    let pricing = PricingPolicy::NoProviderCharge {
        currency: "USD".into(),
        provenance: "Explicit local fixture only".into(),
        acknowledged: true,
    };
    let budget = Budget {
        currency: "USD".into(),
        limit_micros: 0,
    };
    let grant = rt
        .store
        .save_analysis_grant(
            &disclosure,
            AnalysisAuthorization {
                source_fingerprint: disclosure.source_fingerprint.clone(),
                provider_fingerprint: provider.config_fingerprint.clone(),
                budget: budget.clone(),
                accept_unknown_pricing: true,
                allow_external_processing: true,
                pricing: pricing.clone(),
            },
        )
        .unwrap();
    let worker =
        WorkerSupervisor::trusted_script(PathBuf::from("/usr/bin/python3"), SCRIPT.into()).unwrap();
    let engine = CourseEngine::new(&rt);
    let plan = engine
        .analyze_all(
            &c.id,
            &grant,
            || Ok(config()),
            &worker,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    let approval = engine
        .plan_approve(
            &c.id,
            plan.revision,
            &plan.fingerprint,
            &provider.config_fingerprint,
            budget,
            pricing,
        )
        .unwrap();
    engine
        .generate_compiled(
            &c.id,
            plan.revision,
            &approval.id,
            || Ok(config()),
            &worker,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    let syllabus: Syllabus = serde_json::from_value(approval.plan.clone()).unwrap();
    let first = &syllabus.lessons[0].id;
    let second = &syllabus.lessons[1].id;
    let baseline_costs =
        serde_json::to_value(rt.store.costs_get(&c.id, plan.revision).unwrap()).unwrap();
    let original_binding = rt
        .store
        .completed_binding_at(&c.id, plan.revision, &lesson_task_key(first))
        .unwrap();
    assert_eq!(rt.detail(&c.id).unwrap().state, "needs_review");
    let export_parent = dir.path().canonicalize().unwrap();
    assert!(rt
        .export_to_directory(&c.id, plan.revision, &export_parent, false, false)
        .is_err());
    rt.store
        .save_reading_progress(
            &c.id,
            plan.revision,
            ManualProgress {
                revision: plan.revision,
                last_lesson_id: Some(first.clone()),
                position: 1.,
                completed_lesson_ids: vec![first.clone()],
            },
        )
        .unwrap();
    assert!(engine
        .lesson_get(&c.id, plan.revision, first)
        .unwrap()
        .review
        .is_none());
    let request = decision(
        &engine,
        &c.id,
        plan.revision,
        first,
        ReviewDecision::Accepted,
        "Compared all assigned source sections",
    );
    let mut invalid = request.clone();
    invalid.acknowledge_source_review = false;
    assert!(engine.lesson_review_save(&invalid).is_err());
    for field in 0..4 {
        let mut bad = request.clone();
        match field {
            0 => bad.target.lesson_sha256 = "f".repeat(64),
            1 => bad.target.validation_sha256 = "e".repeat(64),
            2 => bad.target.revision += 1,
            _ => bad.target.approval_id = uuid::Uuid::new_v4().to_string(),
        };
        assert!(engine.lesson_review_save(&bad).is_err());
    }
    let accepted = engine.lesson_review_save(&request).unwrap();
    assert_eq!(accepted.reviewer, "local_operator");
    chrono::DateTime::parse_from_rfc3339(&accepted.created_at).unwrap();
    assert!(accepted.created_at.ends_with('Z'));
    assert_eq!(engine.lesson_review_save(&request).unwrap(), accepted);
    assert_eq!(
        rt.store
            .lesson_review_history(&c.id, plan.revision, first)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        engine
            .lesson_get(&c.id, plan.revision, first)
            .unwrap()
            .validation
            .state,
        ValidationState::Passed
    );
    assert_eq!(rt.detail(&c.id).unwrap().state, "needs_review");
    let second_request = decision(
        &engine,
        &c.id,
        plan.revision,
        second,
        ReviewDecision::Accepted,
        "",
    );
    engine.lesson_review_save(&second_request).unwrap();
    assert_eq!(rt.detail(&c.id).unwrap().state, "ready");
    let snapshot = rt.output_snapshot(&c.id).unwrap().unwrap();
    assert!(snapshot.missing_outputs.is_empty());
    rt.export_to_directory(&c.id, plan.revision, &export_parent, false, false)
        .unwrap();
    let exported = export_parent.join(format!("course-{}-r{}", c.id, plan.revision));
    assert!(std::fs::read_to_string(exported.join("lesson-001.md"))
        .unwrap()
        .contains("Source reviewed by local operator"));
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(exported.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["source_reviews"].as_array().unwrap().len(), 2);
    let mut stale = request.clone();
    stale.decision = ReviewDecision::NeedsCorrection;
    stale.note = "Unsupported implication".into();
    assert!(engine.lesson_review_save(&stale).is_err());
    let correction = decision(
        &engine,
        &c.id,
        plan.revision,
        first,
        ReviewDecision::NeedsCorrection,
        "Remove an unsupported implication",
    );
    engine.lesson_review_save(&correction).unwrap();
    assert_eq!(rt.detail(&c.id).unwrap().state, "needs_review");
    assert!(rt
        .export_to_directory(&c.id, plan.revision, &export_parent, true, false)
        .is_err());
    assert_eq!(
        rt.store
            .lesson_review_history(&c.id, plan.revision, first)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        rt.store
            .lesson_review_history(&c.id, plan.revision, first)
            .unwrap()[1],
        accepted
    );
    assert!(conn
        .lock()
        .execute(
            "UPDATE course_lesson_reviews SET note='changed' WHERE id=?1",
            [&accepted.id]
        )
        .is_err());
    assert!(conn
        .lock()
        .execute(
            "DELETE FROM course_lesson_reviews WHERE id=?1",
            [&accepted.id]
        )
        .is_err());
    let body: String = conn
        .lock()
        .query_row(
            "SELECT body FROM course_sections WHERE source_id=?1 AND ordinal=0",
            [&source.id],
            |r| r.get(0),
        )
        .unwrap();
    let mut changed: serde_json::Value = serde_json::from_str(&body).unwrap();
    changed["text"] = json!("Altered labels");
    conn.lock()
        .execute(
            "UPDATE course_sections SET body=?1 WHERE source_id=?2 AND ordinal=0",
            rusqlite::params![changed.to_string(), source.id],
        )
        .unwrap();
    assert!(engine.lesson_review_save(&correction).is_err());
    assert_ne!(rt.detail(&c.id).unwrap().state, "ready");
    conn.lock()
        .execute(
            "UPDATE course_sections SET body=?1 WHERE source_id=?2 AND ordinal=0",
            rusqlite::params![body, source.id],
        )
        .unwrap();
    let final_binding = rt
        .store
        .completed_binding_at(&c.id, plan.revision, &lesson_task_key(first))
        .unwrap();
    assert_eq!(original_binding.assets, final_binding.assets);
    assert_eq!(
        baseline_costs,
        serde_json::to_value(rt.store.costs_get(&c.id, plan.revision).unwrap()).unwrap()
    );
    let accepted_again = decision(
        &engine,
        &c.id,
        plan.revision,
        first,
        ReviewDecision::Accepted,
        "Compared the sources again",
    );
    engine.lesson_review_save(&accepted_again).unwrap();
    assert_eq!(rt.detail(&c.id).unwrap().state, "ready");
    let current = rt.store.get(&c.id).unwrap();
    let revised = engine
        .plan_approve(
            &c.id,
            current.revision,
            &current.fingerprint,
            &provider.config_fingerprint,
            Budget {
                currency: "USD".into(),
                limit_micros: 1,
            },
            rt.store.production_pricing(&approval.id).unwrap(),
        )
        .unwrap();
    assert!(revised.revision > plan.revision);
    assert!(engine
        .lesson_get(&c.id, revised.revision, first)
        .unwrap()
        .review
        .is_none());
    assert!(engine.lesson_review_save(&accepted_again).is_err());
    assert_eq!(rt.detail(&c.id).unwrap().state, "needs_review");
    assert_eq!(
        rt.store
            .lesson_review_history(&c.id, plan.revision, first)
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        baseline_costs,
        serde_json::to_value(rt.store.costs_get(&c.id, revised.revision).unwrap()).unwrap()
    );
    drop(rt);
    let fresh = CourseRuntime::open(conn.clone(), &path).unwrap();
    assert_eq!(fresh.detail(&c.id).unwrap().state, "needs_review");

    // A valid same-revision replacement invalidates the old review, but must
    // still allow a new exact-target decision with the token returned by GET.
    let engine = CourseEngine::new(&fresh);
    let before_replacement = decision(
        &engine,
        &c.id,
        revised.revision,
        first,
        ReviewDecision::Accepted,
        "Compared original artifact",
    );
    let prior_review = engine.lesson_review_save(&before_replacement).unwrap();
    let view = engine.lesson_get(&c.id, revised.revision, first).unwrap();
    let mut replacement = view.lesson;
    replacement
        .explanation_markdown
        .push_str("\n\nEdited source-based explanation.");
    let mut validation = view.validation;
    validation.state = ValidationState::NeedsReview;
    validation.checks.clear();
    validation.issues = vec!["Edited artifact requires fresh source review".into()];
    let lesson_ref = engine.publish_json(&replacement).unwrap();
    let validation_ref = engine.publish_json(&validation).unwrap();
    let binding = fresh
        .store
        .completed_binding_at(&c.id, revised.revision, &lesson_task_key(first))
        .unwrap();
    let mut replacement_task = binding.task.clone();
    let mut replacement_assets = binding.assets;
    for asset in &mut replacement_assets {
        let reference = if asset.name == "lesson" {
            &lesson_ref
        } else if asset.name == "validation" {
            &validation_ref
        } else {
            continue;
        };
        asset.sha256 = reference.sha256.clone();
        asset.bytes = reference.bytes;
    }
    replacement_task.result = Some(json!({"assets":replacement_assets}));
    {
        // Fixture-only replacement models a newly bound saved edit. Original
        // content-addressed artifacts and append-only audit rows are untouched.
        let mut db = conn.lock();
        let tx = db.transaction().unwrap();
        for asset in &replacement_assets {
            tx.execute("UPDATE course_task_assets SET sha256=?1,bytes=?2 WHERE course_id=?3 AND revision=?4 AND task_key=?5 AND asset_key=?6", rusqlite::params![asset.sha256,asset.bytes,c.id,revised.revision,replacement_task.key,asset.name]).unwrap();
        }
        tx.execute(
            "UPDATE course_tasks SET body=?1 WHERE course_id=?2 AND revision=?3 AND task_key=?4",
            rusqlite::params![
                serde_json::to_string(&replacement_task).unwrap(),
                c.id,
                revised.revision,
                replacement_task.key
            ],
        )
        .unwrap();
        tx.commit().unwrap();
    }
    let replaced = engine.lesson_get(&c.id, revised.revision, first).unwrap();
    assert!(replaced.review.is_none());
    assert_eq!(replaced.validation.state, ValidationState::NeedsReview);
    assert!(engine.lesson_review_save(&before_replacement).is_err());
    let new_target = decision(
        &engine,
        &c.id,
        revised.revision,
        first,
        ReviewDecision::Accepted,
        "Compared replacement artifact",
    );
    assert!(new_target.expected_review_id.is_none());
    let new_review = engine.lesson_review_save(&new_target).unwrap();
    assert_eq!(engine.lesson_review_save(&new_target).unwrap(), new_review);
    let mut stale_new_target = new_target.clone();
    stale_new_target.decision = ReviewDecision::NeedsCorrection;
    stale_new_target.note = "A fresh reason".into();
    assert!(engine.lesson_review_save(&stale_new_target).is_err());
    let correction = decision(
        &engine,
        &c.id,
        revised.revision,
        first,
        ReviewDecision::NeedsCorrection,
        "A fresh replacement correction",
    );
    engine.lesson_review_save(&correction).unwrap();
    let history = fresh
        .store
        .lesson_review_history(&c.id, revised.revision, first)
        .unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(history[2], prior_review);
    assert_eq!(history[1], new_review);
    assert_eq!(
        engine
            .lesson_get(&c.id, revised.revision, first)
            .unwrap()
            .validation
            .state,
        ValidationState::NeedsReview
    );
    assert_eq!(
        baseline_costs,
        serde_json::to_value(fresh.store.costs_get(&c.id, revised.revision).unwrap()).unwrap()
    );
}
