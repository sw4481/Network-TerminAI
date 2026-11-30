#![cfg(unix)]
//! Mocked provider results over REAL isolated child pipes, artifacts, ledger and persistence.
use ccie_terminal_lib::courses::{engine::*, runtime::CourseRuntime, store::*, worker::*};
use parking_lot::Mutex;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
fn config() -> ProviderConfig {
    ProviderConfig {
        provider: "vllm".into(),
        model: "fixture".into(),
        api_key: None,
        base_url: Some("http://localhost:8000/v1".into()),
    }
}
fn setup() -> (tempfile::TempDir, CourseRuntime, Course, AnalysisGrant) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let r = CourseRuntime::open(
        Arc::new(Mutex::new(
            ccie_terminal_lib::db::open_and_migrate(&path).unwrap(),
        )),
        &path,
    )
    .unwrap();
    let c = r
        .store
        .create(
            "Book",
            Intake {
                baseline: "new".into(),
                goals: "all sections".into(),
                study_minutes: 60,
                mode: CoverageMode::Full,
                generate_videos: false,
            },
        )
        .unwrap();
    r.store
        .attach_source(
            &c.id,
            c.revision,
            SourceDraft {
                title: "book".into(),
                kind: SourceKind::Pdf,
                origin: SourceOrigin::Local {
                    display_name: "book.pdf".into(),
                },
                sha256: "a".repeat(64),
                bytes: 100,
                extractor_version: "fixture".into(),
                warnings: vec![],
            },
            (0..12)
                .map(|ordinal| SourceSection {
                    ordinal,
                    locator: Locator::Pdf { page: ordinal + 1 },
                    status: SectionStatus::Ready,
                    text: if ordinal == 11 {
                        "late sentinel".into()
                    } else {
                        format!("section {ordinal}")
                    },
                })
                .collect(),
        )
        .unwrap();
    let c = r.store.get(&c.id).unwrap();
    let p = public_provider(&config()).unwrap();
    let d = r.store.analysis_disclosure(&c.id, c.revision, p).unwrap();
    let g = r
        .store
        .save_analysis_grant(
            &d,
            AnalysisAuthorization {
                source_fingerprint: d.source_fingerprint.clone(),
                provider_fingerprint: d.provider.config_fingerprint.clone(),
                budget: Budget {
                    currency: "USD".into(),
                    limit_micros: 0,
                },
                accept_unknown_pricing: true,
                allow_external_processing: true,
                pricing: PricingPolicy::NoProviderCharge {
                    currency: "USD".into(),
                    provenance: "mock process; no provider invoked".into(),
                    acknowledged: true,
                },
            },
        )
        .unwrap();
    (dir, r, c, g)
}
fn worker() -> WorkerSupervisor {
    worker_with_short_quotes(false)
}
fn worker_with_short_quotes(short: bool) -> WorkerSupervisor {
    worker_options(short, false, 0)
}
fn worker_options(short: bool, repair: bool, diagram: u8) -> WorkerSupervisor {
    let script = r#"
import json,sys
r=json.loads(sys.stdin.readline()); p=r['inference']['prompt']
if r['task_id'].startswith('lesson_'):
 raw=p.split(' Plan DATA: ',1)[1]; plan,raw=raw.split('. Source DATA: ',1); plan=json.loads(plan); sources=json.loads(raw)
 if REPAIR_TEST and plan['id']=='part_1_0' and r['attempt']>1:
  assert 'Previous validation issues DATA:' in p and 'unsupported procedural detail' in p
 citations=[{'evidence_id':i,'quote':t.split()[0] if SHORT_QUOTES else ' '.join(t.split())} for i,t in sources.items()]
 example_citations=[dict(citations[0])]
 if DIAGRAM_MODE==5: example_citations[0]['quote']='unverifiable example quotation'
 if DIAGRAM_MODE==6: example_citations[0]['evidence_id']='foreign:0'
 if DIAGRAM_MODE==3: citations.append({'evidence_id':next(iter(sources)),'quote':'unverifiable extra quotation'})
 if DIAGRAM_MODE==4: citations[0]['quote']='unverifiable only quotation'
 if DIAGRAM_MODE==7: citations[0]['evidence_id']='foreign:0'
 c={'explanation_markdown':'Grounded full explanation of all retained evidence.','worked_examples':[{'title':'Demonstration','hypothetical':True,'steps':['Observe the given evidence','Apply the stated principle'],'result':'Demonstrated outcome','citations':example_citations}],'misconceptions':['A hypothetical example is not an observed event.'],'diagrams':([{'title':'Optional diagram','kind':'text','body':next(iter(sources.values())),'citations':[{'evidence_id':next(iter(sources)) if DIAGRAM_MODE==1 else 'foreign:0','quote':'unverifiable invented quotation'}]}] if DIAGRAM_MODE in (1,2) else []),'citations':citations,'conflicts':[],'limitations':['Deterministic fixture, not factual certification.']}
elif r['task_id'].startswith('support_'):
 lesson=json.loads(p.split('Lesson DATA: ',1)[1].split('. Evidence DATA: ',1)[0])
 if SHORT_QUOTES and lesson['id']=='part_1_0':
  assert 'late sentinel' in p.split('. Evidence DATA: ',1)[1]
  approved=json.loads(p.split('Approved plan DATA: ',1)[1].split('. Lesson DATA: ',1)[0])
  assert approved['id']==lesson['id'] and approved['prerequisites']==['fixture prerequisite']
 c={'supported':False,'issues':['unsupported procedural detail']} if REPAIR_TEST and lesson['id']=='part_1_0' and r['attempt']==1 else {'supported':True,'issues':[]}
elif r['task_id'].startswith('summary_'):
 data=json.loads(p.split('DATA:\n',1)[1])
 c={'grounding_contract':'source_roles_v1','summaries':[{'evidence_id':i,'summary':t,'issues':[],'role':'substantive'} for i,t in data]}
elif r['task_id'].startswith('plan_'):
 data=json.loads(p.split('DATA:\n',1)[1])
 c={'lessons':[{'title':'Grounded','objectives':['understand'],'prerequisites':['fixture prerequisite'] if SHORT_QUOTES else [],'study_minutes':10,'evidence_ids':[s['evidence_id'] for s in data],'video_rationale':None,'video_seconds':None}],'synopsis':'all fragment topics, including late sentinel'}
elif r['task_id']=='course_synthesis_roles_v1':
 data=json.loads(p.split('DATA:\n',1)[1])
 # The model must receive a valid example containing actual IDs, never title placeholders.
 assert ('"lesson_order":'+json.dumps([l['id'] for l in data['lessons']],separators=(',',':'))) in p.split('DATA:\n',1)[0]
 c={'title':'Whole source course','lesson_order':[l['id'] for l in data['lessons']],'conflicts':[]}
else:raise AssertionError('Consolidation must not run when the full synthesis request already fits')
if r.get('curriculum') and r['task_id'].startswith('plan_'):
 c['coverage']={i:[n for n,l in enumerate(c['lessons']) if i in l['evidence_ids']] for i in r['curriculum']['evidence_ids']}
 c['coverage_contract']='source_anchors_v1'
 for l in c['lessons']:
  l['primary_evidence_id']=l['evidence_ids'][0]; del l['evidence_ids']
print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],type='completed',result={'content':json.dumps(c),'usage':{'input_tokens':12,'output_tokens':4,'provider_request_id':'fixture'},'finish_reason':'stop'})))
"#;
    WorkerSupervisor::trusted_script(
        PathBuf::from("/usr/bin/python3"),
        format!(
            "SHORT_QUOTES={}\nREPAIR_TEST={}\nDIAGRAM_MODE={}\n{}",
            if short { "True" } else { "False" },
            if repair { "True" } else { "False" },
            diagram,
            script
        ),
    )
    .unwrap()
}
#[tokio::test]
async fn all_lessons_generate_upfront_and_completed_reads_and_replays_do_not_dispatch() {
    let (_dir, r, c, g) = setup();
    let e = CourseEngine::new(&r);
    let w = worker();
    let saved = e
        .analyze_all(&c.id, &g, || Ok(config()), &w, ProbeCancellation::new())
        .await
        .unwrap();
    let p = public_provider(&config()).unwrap();
    let approval = e
        .plan_approve(
            &c.id,
            saved.revision,
            &saved.fingerprint,
            &p.config_fingerprint,
            Budget {
                currency: "USD".into(),
                limit_micros: 0,
            },
            PricingPolicy::NoProviderCharge {
                currency: "USD".into(),
                provenance: "mocked provider only".into(),
                acknowledged: true,
            },
        )
        .unwrap();
    let output = e
        .generate_all(
            &c.id,
            approval.revision,
            &approval.id,
            || Ok(config()),
            &w,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert!(output.missing_outputs.is_empty());
    assert_eq!(output.validation.state, ValidationState::Passed);
    assert_eq!(
        output
            .assets
            .iter()
            .filter(|a| a.role == AssetRole::Lesson)
            .count(),
        2
    );
    assert!(output.assets.iter().all(|a| !matches!(
        a.role,
        AssetRole::Video | AssetRole::Captions | AssetRole::Transcript
    )));
    let lesson = e.lesson_get(&c.id, approval.revision, "part_1_0").unwrap();
    assert_eq!(lesson.validation.state, ValidationState::Passed);
    assert!(lesson
        .lesson
        .citations
        .iter()
        .any(|c| c.quote.as_deref() == Some("late sentinel")));
    let calls = AtomicUsize::new(0);
    e.generate_all(
        &c.id,
        approval.revision,
        &approval.id,
        || {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(config())
        },
        &w,
        ProbeCancellation::new(),
    )
    .await
    .unwrap();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "completed replay must not invoke provider dispatch path"
    );
    assert_eq!(r.store.cost_summary(&c.id).unwrap().unknown_count, 0);
    let support = r
        .store
        .completed_binding_at(&c.id, approval.revision, &support_task_key("part_1_0"))
        .unwrap();
    let artifact = &support.assets[0];
    std::fs::write(
        _dir.path().join("db.courses-assets").join(&artifact.sha256),
        b"corrupt",
    )
    .unwrap();
    assert!(
        e.lesson_get(&c.id, approval.revision, "part_1_0").is_err(),
        "corrupt support proof must not remain passed"
    );
}
#[tokio::test]
async fn missing_selected_video_can_never_be_reported_complete() {
    let (_dir, r, c, g) = setup();
    let e = CourseEngine::new(&r);
    let w = worker();
    let c = e
        .analyze_all(&c.id, &g, || Ok(config()), &w, ProbeCancellation::new())
        .await
        .unwrap();
    let mut syllabus = e.plan_get(&c.id).unwrap().syllabus.unwrap();
    let mut intake = c.intake;
    intake.generate_videos = true;
    syllabus.lessons[0].video.selected = true;
    syllabus.lessons[0].video.rationale = Some("a process demonstration".into());
    syllabus.lessons[0].video.estimated_seconds = Some(20);
    let c = e.plan_save(&c.id, c.revision, intake, syllabus).unwrap();
    let p = public_provider(&config()).unwrap();
    let a = e
        .plan_approve(
            &c.id,
            c.revision,
            &c.fingerprint,
            &p.config_fingerprint,
            Budget {
                currency: "USD".into(),
                limit_micros: 0,
            },
            PricingPolicy::NoProviderCharge {
                currency: "USD".into(),
                provenance: "fixture".into(),
                acknowledged: true,
            },
        )
        .unwrap();
    let output = e
        .generate_all(
            &c.id,
            a.revision,
            &a.id,
            || Ok(config()),
            &w,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(output.validation.state, ValidationState::NeedsReview);
    assert_eq!(output.missing_outputs.len(), 3);
    assert!(
        r.store
            .get_task(&c.id, &media_task_key("part_0_0"))
            .unwrap()
            .status
            != TaskStatus::Completed
    );
}
#[tokio::test]
async fn dropped_analysis_future_retains_unknown_submitted_liability() {
    let (_dir, r, c, _) = setup();
    // Unknown monetary liability applies to metered requests, not an explicitly free tariff.
    let disclosure = r
        .store
        .analysis_disclosure(&c.id, c.revision, public_provider(&config()).unwrap())
        .unwrap();
    let g = r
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
                    provenance: "Synthetic metered cancellation".into(),
                },
            },
        )
        .unwrap();
    let e = CourseEngine::new(&r);
    let w = WorkerSupervisor::trusted_script(
        PathBuf::from("/usr/bin/python3"),
        "import sys,time;sys.stdin.readline();time.sleep(10)".into(),
    )
    .unwrap();
    let result = tokio::time::timeout(
        std::time::Duration::from_millis(100),
        e.analyze_all(&c.id, &g, || Ok(config()), &w, ProbeCancellation::new()),
    )
    .await;
    assert!(result.is_err());
    assert_eq!(r.store.cost_summary(&c.id).unwrap().unknown_count, 1);
    assert_eq!(r.store.get(&c.id).unwrap().revision, c.revision);
}
#[tokio::test]
async fn support_check_receives_retained_source_beyond_short_display_quotes() {
    let (_dir, r, c, g) = setup();
    let engine = CourseEngine::new(&r);
    let worker = worker_with_short_quotes(true);
    let saved = engine
        .analyze_all(
            &c.id,
            &g,
            || Ok(config()),
            &worker,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    let provider = public_provider(&config()).unwrap();
    let approval = engine
        .plan_approve(
            &c.id,
            saved.revision,
            &saved.fingerprint,
            &provider.config_fingerprint,
            Budget {
                currency: "USD".into(),
                limit_micros: 0,
            },
            PricingPolicy::NoProviderCharge {
                currency: "USD".into(),
                provenance: "Synthetic context fidelity test".into(),
                acknowledged: true,
            },
        )
        .unwrap();
    let output = engine
        .generate_all(
            &c.id,
            saved.revision,
            &approval.id,
            || Ok(config()),
            &worker,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(output.validation.state, ValidationState::Passed);
    let lesson = engine
        .lesson_get(&c.id, saved.revision, "part_1_0")
        .unwrap();
    assert!(lesson
        .lesson
        .citations
        .iter()
        .any(|citation| citation.quote.as_deref() == Some("late")));
}

#[tokio::test]
async fn pdf_quote_whitespace_is_restored_to_the_exact_retained_source() {
    let (_dir, r, c, _) = setup();
    r.store
        .attach_source(
            &c.id,
            c.revision,
            SourceDraft {
                title: "PDF spacing".into(),
                kind: SourceKind::Pdf,
                origin: SourceOrigin::Local {
                    display_name: "spacing.pdf".into(),
                },
                sha256: "b".repeat(64),
                bytes: 100,
                extractor_version: "fixture".into(),
                warnings: vec![],
            },
            vec![SourceSection {
                ordinal: 0,
                locator: Locator::Pdf { page: 1 },
                status: SectionStatus::Ready,
                text: "routing\n   lookup (route[1])".into(),
            }],
        )
        .unwrap();
    let current = r.store.get(&c.id).unwrap();
    let provider = public_provider(&config()).unwrap();
    let disclosure = r
        .store
        .analysis_disclosure(&c.id, current.revision, provider.clone())
        .unwrap();
    let pricing = PricingPolicy::NoProviderCharge {
        currency: "USD".into(),
        provenance: "Synthetic whitespace regression".into(),
        acknowledged: true,
    };
    let grant = r
        .store
        .save_analysis_grant(
            &disclosure,
            AnalysisAuthorization {
                source_fingerprint: disclosure.source_fingerprint.clone(),
                provider_fingerprint: provider.config_fingerprint.clone(),
                budget: Budget {
                    currency: "USD".into(),
                    limit_micros: 0,
                },
                pricing: pricing.clone(),
                accept_unknown_pricing: true,
                allow_external_processing: true,
            },
        )
        .unwrap();
    let engine = CourseEngine::new(&r);
    let worker = worker();
    let saved = engine
        .analyze_all(
            &c.id,
            &grant,
            || Ok(config()),
            &worker,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    let syllabus = engine.plan_get(&c.id).unwrap().syllabus.unwrap();
    let approval = engine
        .plan_approve(
            &c.id,
            saved.revision,
            &saved.fingerprint,
            &provider.config_fingerprint,
            Budget {
                currency: "USD".into(),
                limit_micros: 0,
            },
            pricing,
        )
        .unwrap();
    let output = engine
        .generate_all(
            &c.id,
            saved.revision,
            &approval.id,
            || Ok(config()),
            &worker,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(output.validation.state, ValidationState::Passed);
    assert!(syllabus.lessons.iter().any(|plan| engine
        .lesson_get(&c.id, saved.revision, &plan.id)
        .unwrap()
        .lesson
        .citations
        .iter()
        .any(|citation| citation.quote.as_deref() == Some("routing\n   lookup (route[1])"))));
}

#[tokio::test]
async fn targeted_content_repair_uses_feedback_and_preserves_completed_lessons() {
    use ccie_terminal_lib::courses::service::{JobAction, JobState};
    let (_dir, r, c, grant) = setup();
    let engine = CourseEngine::new(&r);
    let worker = worker_options(false, true, 0);
    let saved = engine
        .analyze_all(
            &c.id,
            &grant,
            || Ok(config()),
            &worker,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    let provider = public_provider(&config()).unwrap();
    let approval = engine
        .plan_approve(
            &c.id,
            saved.revision,
            &saved.fingerprint,
            &provider.config_fingerprint,
            Budget {
                currency: "USD".into(),
                limit_micros: 0,
            },
            PricingPolicy::NoProviderCharge {
                currency: "USD".into(),
                provenance: "Synthetic content-repair regression".into(),
                acknowledged: true,
            },
        )
        .unwrap();
    let job = r
        .store
        .start_job(
            &c.id,
            saved.revision,
            "generation",
            Some(approval.id.clone()),
            JobAction::Generation {
                approval_id: approval.id.clone(),
            },
        )
        .unwrap();
    assert!(engine
        .generate_all(
            &c.id,
            saved.revision,
            &approval.id,
            || Ok(config()),
            &worker,
            ProbeCancellation::new()
        )
        .await
        .is_err());
    r.store
        .finish_job(
            &c.id,
            &job.id,
            JobState::Failed,
            Some("Synthetic unsupported content".into()),
            None,
            None,
        )
        .unwrap();
    let completed = lesson_task_key("part_0_0");
    assert_eq!(
        r.store.get_task(&c.id, &completed).unwrap().status,
        TaskStatus::Completed
    );
    r.store
        .restart_production_job(
            &c.id,
            saved.revision,
            &job.id,
            Some(&lesson_task_key("part_1_0")),
        )
        .unwrap();
    let output = engine
        .generate_all(
            &c.id,
            saved.revision,
            &approval.id,
            || Ok(config()),
            &worker,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(output.validation.state, ValidationState::Passed);
    assert_eq!(r.store.get_task(&c.id, &completed).unwrap().attempt, 1);
    assert_eq!(
        r.store
            .costs_get(&c.id, saved.revision)
            .unwrap()
            .iter()
            .filter(|cost| cost.task_key == completed)
            .count(),
        1
    );
}

#[tokio::test]
async fn citation_metadata_uses_retained_source_and_rejects_foreign_references() {
    for mode in [1, 2, 3, 4, 5, 6, 7] {
        let (_dir, r, c, grant) = setup();
        let engine = CourseEngine::new(&r);
        let worker = worker_options(false, false, mode);
        let saved = engine
            .analyze_all(
                &c.id,
                &grant,
                || Ok(config()),
                &worker,
                ProbeCancellation::new(),
            )
            .await
            .unwrap();
        let syllabus = engine.plan_get(&c.id).unwrap().syllabus.unwrap();
        let provider = public_provider(&config()).unwrap();
        let approval = engine
            .plan_approve(
                &c.id,
                saved.revision,
                &saved.fingerprint,
                &provider.config_fingerprint,
                Budget {
                    currency: "USD".into(),
                    limit_micros: 0,
                },
                PricingPolicy::NoProviderCharge {
                    currency: "USD".into(),
                    provenance: "Synthetic optional quote assurance test".into(),
                    acknowledged: true,
                },
            )
            .unwrap();
        let result = engine
            .generate_all(
                &c.id,
                saved.revision,
                &approval.id,
                || Ok(config()),
                &worker,
                ProbeCancellation::new(),
            )
            .await;
        if mode == 2 || mode == 6 || mode == 7 {
            assert!(result.is_err(), "Foreign sources must remain rejected");
            continue;
        }
        assert_eq!(result.unwrap().validation.state, ValidationState::Passed);
        let lesson = engine
            .lesson_get(&c.id, saved.revision, &syllabus.lessons[0].id)
            .unwrap()
            .lesson;
        if mode == 1 || mode == 5 {
            let citation = if mode == 1 {
                &lesson.diagrams[0].citations[0]
            } else {
                &lesson.worked_examples[0].citations[0]
            };
            assert!(citation.quote.is_none());
            assert!(lesson
                .limitations
                .iter()
                .any(|message| message.contains("unverifiable supporting quotation")));
        } else if mode == 4 {
            assert!(lesson
                .limitations
                .iter()
                .any(|message| message.contains("navigation excerpt")));
            assert_eq!(
                lesson.citations.len(),
                syllabus.lessons[0].evidence_ids.len()
            );
            assert!(lesson.citations.iter().all(|citation| !citation
                .quote
                .as_deref()
                .unwrap()
                .contains("unverifiable")));
        } else {
            assert!(lesson
                .limitations
                .iter()
                .any(|message| message.contains("redundant quotation")));
            assert_eq!(
                lesson.citations.len(),
                syllabus.lessons[0].evidence_ids.len()
            );
        }
        assert!(lesson
            .citations
            .iter()
            .all(|citation| citation.quote.is_some()));
    }
}

#[tokio::test]
async fn source_wide_analysis_accounts_for_the_last_section_and_resumes_checkpoints() {
    let (_dir, r, c, g) = setup();
    let e = CourseEngine::new(&r);
    let w = worker();
    let calls = AtomicUsize::new(0);
    let saved = || {
        let n = calls.fetch_add(1, Ordering::SeqCst);
        let mut config = config();
        if n >= 2 {
            config.model = "changed".into();
        }
        Ok(config)
    };
    assert!(e
        .analyze_all(&c.id, &g, saved, &w, ProbeCancellation::new())
        .await
        .is_err());
    assert_eq!(r.store.get(&c.id).unwrap().revision, c.revision);
    let saved = e
        .analyze_all(&c.id, &g, || Ok(config()), &w, ProbeCancellation::new())
        .await
        .unwrap();
    let view = e.plan_get(&c.id).unwrap();
    assert!(view.analysis_complete);
    let syllabus = view.syllabus.unwrap();
    assert_eq!(syllabus.lessons.len(), 2);
    assert!(syllabus.lessons[1]
        .evidence_ids
        .iter()
        .any(|id| id.ends_with(":11")));
    let page = e.coverage_get(&c.id, saved.revision, 0, 100).unwrap();
    assert_eq!(page.total, 12);
    assert!(page
        .entries
        .iter()
        .all(|c| c.category == CoverageCategory::Included));
    assert!(saved.active_approval_id.is_none());
    assert_eq!(r.store.cost_summary(&c.id).unwrap().known_micros, 0);
}
