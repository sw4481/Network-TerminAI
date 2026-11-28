#![cfg(unix)]
//! Offline public coordinator and persisted job diagnostics, with synthetic receipts only.
use ccie_terminal_lib::courses::{
    engine::*,
    runtime::CourseRuntime,
    service::{JobAction, JobState},
    store::*,
    worker::*,
};
use parking_lot::Mutex;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

fn config() -> ProviderConfig {
    ProviderConfig {
        provider: "vllm".into(),
        model: "fixture".into(),
        api_key: None,
        base_url: Some("http://localhost:8000/v1".into()),
    }
}
const SCRIPT: &str = r#"
import json,sys
r=json.loads(sys.stdin.readline()); task=r['task_id']
if r['operation']=='compiler_capabilities': result={'available':True,'version':'1.7.4'}
elif r['operation']=='compile_block':
 p=r['compiler']; result={'markdown':'','usage':{'input_tokens':12,'output_tokens':8,'provider_request_id':None},'finish_reason':FINISH,'assignment_sha256':p['assignment_sha256'],'compiler_version':'1.7.4'}
else:
 p=r['inference']['prompt']; d=json.loads(p.split('DATA:\n',1)[1])
 if task.startswith('summary_'): out={'grounding_contract':'source_roles_v1','summaries':[{'evidence_id':i,'summary':'Retained topic','issues':[],'role':'substantive'} for i,t in d]}
 elif task.startswith('plan_'): out={'coverage_contract':'source_anchors_v1','coverage':{x['evidence_id']:[0,1] for x in d},'lessons':[{'title':title,'objectives':['Understand retained concepts'],'prerequisites':[],'study_minutes':10,'primary_evidence_id':d[0]['evidence_id'],'video_rationale':None,'video_seconds':None} for title in ['Retained topic','Independent topic']],'synopsis':'Retained concepts'}
 elif task=='course_synthesis_roles_v1': out={'title':'Retained course','lesson_order':[l['id'] for l in d['lessons']],'conflicts':[]}
 else: raise AssertionError('Unexpected provider request')
 result={'content':json.dumps(out),'usage':{'input_tokens':12,'output_tokens':8,'provider_request_id':None},'finish_reason':'stop'}
print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=task,attempt=r['attempt'],type='completed',result=result)))
"#;

#[tokio::test]
async fn rejected_receipts_keep_static_specific_errors_accounting_and_explicit_retry_gate() {
    for (finish, expected) in [
        (
            "reject_once",
            "native compiler assessment content rejected; explicit inspection/retry required",
        ),
        (
            "prohibited_assessment",
            "native compiler assessment content rejected; explicit inspection/retry required",
        ),
        (
            "prohibited_markup",
            "native compiler active markup rejected; explicit inspection/retry required",
        ),
        (
            "invalid_fence",
            "native compiler malformed code fence; explicit inspection/retry required",
        ),
        (
            "prohibited_output",
            "native compiler prohibited output rejected; explicit inspection/retry required",
        ),
        (
            "private-provider-reason",
            "native compiler output incomplete; explicit inspection/retry required",
        ),
        (
            "stop",
            "native compiler output incomplete; explicit inspection/retry required",
        ),
        (
            "bad_assignment",
            "native block belongs to another compiler assignment",
        ),
        (
            "bad_version",
            "native block belongs to another compiler assignment",
        ),
        (
            "unknown_liability",
            "provider usage unavailable; reconciliation required",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let conn = Arc::new(Mutex::new(
            ccie_terminal_lib::db::open_and_migrate(&path).unwrap(),
        ));
        let runtime = CourseRuntime::open(conn, &path).unwrap();
        let course = runtime
            .store
            .create(
                "Diagnostic",
                Intake {
                    baseline: "new".into(),
                    goals: "learn".into(),
                    study_minutes: 30,
                    mode: CoverageMode::Concise,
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
                    title: "Retained".into(),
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
                    text: "Retained source topic".into(),
                }],
            )
            .unwrap();
        let course = runtime.store.get(&course.id).unwrap();
        let provider = public_provider(&config()).unwrap();
        let disclosure = runtime
            .store
            .analysis_disclosure(&course.id, course.revision, provider.clone())
            .unwrap();
        let pricing = if finish == "unknown_liability" {
            PricingPolicy::Metered {
                currency: "USD".into(),
                input_micros_per_million: 1_000_000,
                output_micros_per_million: 1_000_000,
                provenance: "Offline fixture".into(),
            }
        } else {
            PricingPolicy::NoProviderCharge {
                currency: "USD".into(),
                provenance: "Explicit offline fixture".into(),
                acknowledged: true,
            }
        };
        let budget = Budget {
            currency: "USD".into(),
            limit_micros: 10_000_000,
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
        let mut script = SCRIPT.replace("FINISH", &if finish == "reject_once" {
            "('prohibited_assessment' if p['plan']['title']=='Retained topic' and p['block_index']==1 else 'stop')".into()
        } else if finish == "unknown_liability" { "'prohibited_assessment'".into() } else if finish.starts_with("bad_") { "'stop'".into() } else { serde_json::to_string(finish).unwrap() });
        if finish == "reject_once" || finish.starts_with("bad_") {
            script = script.replace("'markdown':''", "'markdown':'Source-based teaching.\\n\\nThe retained source supplies the outcome.'");
        }
        if finish == "bad_assignment" {
            script = script.replace("p['assignment_sha256']", "'0'*64");
        }
        if finish == "bad_version" {
            script = script.replace("'compiler_version':'1.7.4'", "'compiler_version':'0.0.0'");
        }
        if finish == "unknown_liability" {
            script = script.replacen("'output_tokens':8", "'output_tokens':None", 1);
        }
        let worker =
            WorkerSupervisor::trusted_script(PathBuf::from("/usr/bin/python3"), script).unwrap();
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
        let before = runtime
            .store
            .costs_get(&course.id, saved.revision)
            .unwrap()
            .len();
        let generated = engine
            .generate_compiled(
                &course.id,
                saved.revision,
                &approval.id,
                || Ok(config()),
                &worker,
                ProbeCancellation::new(),
            )
            .await;
        if finish == "reject_once" {
            let output = generated.expect("content rejection must not abort independent lessons");
            assert_eq!(output.validation.state, ValidationState::NeedsReview);
            assert!(!output.missing_outputs.is_empty());
            let syllabus: Syllabus = serde_json::from_value(approval.plan.clone()).unwrap();
            let first = &syllabus.lessons[0];
            let second = &syllabus.lessons[1];
            assert_eq!(
                runtime
                    .store
                    .get_task(&course.id, &lesson_task_key(&first.id))
                    .unwrap()
                    .status,
                TaskStatus::Interrupted
            );
            assert_eq!(
                runtime
                    .store
                    .get_task(&course.id, &lesson_task_key(&second.id))
                    .unwrap()
                    .status,
                TaskStatus::Completed
            );
            assert_eq!(
                runtime
                    .store
                    .costs_get(&course.id, saved.revision)
                    .unwrap()
                    .len(),
                before + 5
            );
            let completed_key = compiler_task_key(&first.id, 0);
            let completed_before = runtime
                .store
                .completed_binding_at(&course.id, saved.revision, &completed_key)
                .unwrap();
            let second_key = lesson_task_key(&second.id);
            let second_before = runtime
                .store
                .completed_binding_at(&course.id, saved.revision, &second_key)
                .unwrap();
            let job = runtime
                .store
                .start_job(
                    &course.id,
                    saved.revision,
                    "generation",
                    Some(approval.id.clone()),
                    JobAction::Generation {
                        approval_id: approval.id.clone(),
                    },
                )
                .unwrap();
            runtime
                .store
                .finish_job(
                    &course.id,
                    &job.id,
                    JobState::NeedsReview,
                    None,
                    None,
                    Some(&output),
                )
                .unwrap();
            let rejected = compiler_task_key(&first.id, 1);
            assert!(runtime
                .store
                .restart_production_job(&course.id, saved.revision, &job.id, None)
                .is_err());
            runtime
                .store
                .restart_production_job(&course.id, saved.revision, &job.id, Some(&rejected))
                .unwrap();
            let completed_after = runtime
                .store
                .completed_binding_at(&course.id, saved.revision, &completed_key)
                .unwrap();
            assert_eq!(
                serde_json::to_value(&completed_before.task).unwrap(),
                serde_json::to_value(&completed_after.task).unwrap()
            );
            assert_eq!(
                serde_json::to_value(&completed_before.assets).unwrap(),
                serde_json::to_value(&completed_after.assets).unwrap()
            );
            let good = WorkerSupervisor::trusted_script(PathBuf::from("/usr/bin/python3"), SCRIPT.replace("FINISH", "'stop'").replace("'markdown':''", "'markdown':'Source-based teaching.\\n\\nThe retained source supplies the outcome.'")).unwrap();
            let repaired = engine
                .generate_compiled(
                    &course.id,
                    saved.revision,
                    &approval.id,
                    || Ok(config()),
                    &good,
                    ProbeCancellation::new(),
                )
                .await
                .unwrap();
            assert_eq!(repaired.validation.state, ValidationState::NeedsReview);
            assert!(repaired
                .missing_outputs
                .iter()
                .all(|missing| missing.ends_with(":support_review")));
            assert_eq!(
                runtime
                    .store
                    .costs_get(&course.id, saved.revision)
                    .unwrap()
                    .len(),
                before + 7
            );
            for (key, original) in [
                (&completed_key, completed_before),
                (&second_key, second_before),
            ] {
                let replayed = runtime
                    .store
                    .completed_binding_at(&course.id, saved.revision, key)
                    .unwrap();
                assert_eq!(
                    serde_json::to_value(original.task).unwrap(),
                    serde_json::to_value(replayed.task).unwrap()
                );
                assert_eq!(
                    serde_json::to_value(original.assets).unwrap(),
                    serde_json::to_value(replayed.assets).unwrap()
                );
            }
            continue;
        }
        let technical = matches!(
            finish,
            "private-provider-reason"
                | "stop"
                | "bad_assignment"
                | "bad_version"
                | "unknown_liability"
        );
        if technical {
            assert_eq!(generated.unwrap_err().to_string(), expected);
        } else {
            let output = generated.unwrap();
            assert_eq!(output.validation.state, ValidationState::NeedsReview);
            assert!(!output.missing_outputs.is_empty());
        }
        let requests = if technical { 1 } else { 2 };
        let costs = runtime.store.costs_get(&course.id, saved.revision).unwrap();
        assert_eq!(costs.len(), before + requests);
        let cost = costs.iter().find(|c| c.approval_id == approval.id).unwrap();
        assert_eq!(
            cost.state,
            if finish == "unknown_liability" {
                CostState::Unknown
            } else {
                CostState::Known
            }
        );
        assert_eq!(cost.usage.input_tokens, Some(12));
        let task = runtime.store.get_task(&course.id, &cost.task_key).unwrap();
        assert_eq!(task.status, TaskStatus::Failed);
        assert!(task.result.as_ref().unwrap().get("receipt").is_some());
        assert_eq!(
            task.result.as_ref().unwrap()["reason"],
            if finish == "unknown_liability" {
                "native compiler assessment content rejected; explicit inspection/retry required"
            } else {
                expected
            }
        );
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
            before + requests
        );
    }
}

#[test]
fn persisted_job_errors_offer_specific_static_corrections() {
    for (failure, expected) in [
        (
            "native compiler assessment content rejected; explicit inspection/retry required",
            "assessment",
        ),
        (
            "native compiler active markup rejected; explicit inspection/retry required",
            "markup",
        ),
        (
            "native compiler malformed code fence; explicit inspection/retry required",
            "fence",
        ),
        (
            "native compiler prohibited output rejected; explicit inspection/retry required",
            "prohibited",
        ),
        (
            "native block belongs to another compiler assignment",
            "assignment",
        ),
        ("private-provider-reason", "Course stage stopped."),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let conn = Arc::new(Mutex::new(
            ccie_terminal_lib::db::open_and_migrate(&path).unwrap(),
        ));
        let runtime = Arc::new(CourseRuntime::open(conn, &path).unwrap());
        let course = runtime
            .store
            .create(
                "Diagnostic",
                Intake {
                    baseline: "new".into(),
                    goals: "learn".into(),
                    study_minutes: 30,
                    mode: CoverageMode::Concise,
                    generate_videos: false,
                },
            )
            .unwrap();
        let job = runtime
            .store
            .start_job(
                &course.id,
                course.revision,
                "import",
                None,
                JobAction::Reselect,
            )
            .unwrap();
        runtime.spawn_workspace_job(job.clone(), move |_, _| async move {
            Err(anyhow::anyhow!(failure))
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let current = runtime.store.job(&course.id, &job.id).unwrap();
            if !current.state.active() {
                assert_eq!(current.state, JobState::Failed);
                let message = current.error.unwrap();
                assert!(
                    message.contains(expected),
                    "unexpected diagnostic: {message}"
                );
                assert!(!message.contains("private-provider-reason"));
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
