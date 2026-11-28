#![cfg(unix)]
//! Real native storage, TXT extractor, isolated NDJSON and export; provider completion is a
//! deterministic local fixture. This does not contact or establish quality of any model.
use ccie_terminal_lib::{
    courses::{
        engine::*,
        runtime::CourseRuntime,
        service::{JobAction, JobResult, JobState},
        sources::CourseSources,
        store::*,
        worker::*,
    },
    db,
};
use parking_lot::Mutex;
use std::{path::PathBuf, sync::Arc, time::Duration};
fn config() -> ProviderConfig {
    ProviderConfig {
        provider: "vllm".into(),
        model: "offline-fixture".into(),
        api_key: None,
        base_url: Some("http://localhost:8000/v1".into()),
    }
}
fn worker() -> WorkerSupervisor {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/src");
    let code = format!(
        "import sys\nsys.path.insert(0,{})\n",
        serde_json::to_string(&source.to_string_lossy()).unwrap()
    ) + r#"
import json
from ccie_sidecar.courses import provider

def complete(config,prompt,**kwargs):
    if ' Plan DATA: ' in prompt:
        raw=prompt.split(' Plan DATA: ',1)[1]; plan,raw=raw.split('. Source DATA: ',1); plan=json.loads(plan); sources=json.loads(raw)
        citations=[{'evidence_id':i,'quote':t} for i,t in sources.items()]
        result={'explanation_markdown':'A grounded explanation of the retained source.','worked_examples':[{'title':'Worked demonstration','hypothetical':True,'steps':['Observe the stated evidence','Follow the described process'],'result':'The described result','citations':[citations[0]]}],'misconceptions':['A hypothetical example is not an observed event.'],'diagrams':[],'citations':citations,'conflicts':[],'limitations':['Offline deterministic fixture, not factual certification.']}
    elif 'supported:bool' in prompt or 'supported:boolean' in prompt:
        result={'supported':True,'issues':[]}
    elif '"summaries"' in prompt:
        data=json.loads(prompt.split('DATA:\n',1)[1]);result={'grounding_contract':'source_roles_v1','summaries':[{'evidence_id':i,'summary':t,'issues':[],'role':'substantive'} for i,t in data]}
    elif 'synopsis' in prompt:
        data=json.loads(prompt.split('DATA:\n',1)[1]);result={'lessons':[{'title':'Study','objectives':['understand the retained source'],'prerequisites':[],'study_minutes':10,'evidence_ids':[s['evidence_id'] for s in data],'video_rationale':None,'video_seconds':None}],'synopsis':'All retained topics including late sentinel'}
    elif 'lesson_order' in prompt:
        data=json.loads(prompt.split('DATA:\n',1)[1]);result={'title':'Offline course','lesson_order':[l['id'] for l in data['lessons']],'conflicts':[]}
    else:
        result={'supported':True,'issues':[]}
    if kwargs.get('curriculum') and 'evidence_ids' in kwargs['curriculum']:
        result['coverage']={i:[n for n,l in enumerate(result['lessons']) if i in l['evidence_ids']] for i in kwargs['curriculum']['evidence_ids']}
        result['coverage_contract']='source_anchors_v1'
        for l in result['lessons']:
            l['primary_evidence_id']=l.pop('evidence_ids')[0]
    return {'content':json.dumps(result),'usage':{'input_tokens':20,'output_tokens':10,'provider_request_id':'offline-fixture'},'finish_reason':'stop'}
provider.complete=complete
from ccie_sidecar.courses.worker import main
main()
"#;
    WorkerSupervisor::trusted_script(PathBuf::from("/usr/bin/python3"), code).unwrap()
}
async fn finished(
    rt: &CourseRuntime,
    id: &str,
    job: &str,
) -> ccie_terminal_lib::courses::service::Job {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let result = rt.store.job(id, job).unwrap();
            if !result.state.active() {
                break result;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn workspace_import_analysis_approval_generation_reader_export_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let conn = Arc::new(Mutex::new(db::open_and_migrate(&path).unwrap()));
    let rt = Arc::new(CourseRuntime::open(conn.clone(), &path).unwrap());
    let c = rt
        .store
        .create(
            "Offline fixture",
            Intake {
                baseline: "new".into(),
                goals: "learn the source".into(),
                study_minutes: 30,
                mode: CoverageMode::Full,
                generate_videos: false,
            },
        )
        .unwrap();
    let file = dir.path().join("source.txt");
    std::fs::write(&file, "Early source evidence.\nLate sentinel is covered.\n").unwrap();
    let job = rt
        .store
        .start_job(&c.id, c.revision, "import", None, JobAction::Reselect)
        .unwrap();
    let id = c.id.clone();
    rt.spawn_workspace_job(job.clone(), move |rt, cancel| async move {
        let source = CourseSources::new(rt, worker())
            .import_file(
                &id,
                "Retained fixture",
                SourceKind::Txt,
                &file,
                Duration::from_secs(20),
                cancel,
            )
            .await?;
        Ok((
            JobResult {
                source_ids: Some(vec![source.id]),
                ..Default::default()
            },
            None,
        ))
    });
    assert_eq!(
        finished(&rt, &c.id, &job.id).await.state,
        JobState::Completed
    );
    let c = rt.store.get(&c.id).unwrap();
    assert!(c.revision > job.revision);
    let provider = public_provider(&config()).unwrap();
    let d = rt
        .store
        .analysis_disclosure(&c.id, c.revision, provider.clone())
        .unwrap();
    let pricing = PricingPolicy::NoProviderCharge {
        currency: "USD".into(),
        provenance: "Explicit local fixture; no provider is contacted".into(),
        acknowledged: true,
    };
    let grant = rt
        .store
        .save_analysis_grant(
            &d,
            AnalysisAuthorization {
                source_fingerprint: d.source_fingerprint.clone(),
                provider_fingerprint: provider.config_fingerprint.clone(),
                budget: Budget {
                    currency: "USD".into(),
                    limit_micros: 0,
                },
                accept_unknown_pricing: true,
                allow_external_processing: true,
                pricing: pricing.clone(),
            },
        )
        .unwrap();
    let job = rt
        .store
        .start_job(
            &c.id,
            c.revision,
            "analysis",
            None,
            JobAction::Analysis {
                grant_id: grant.id.clone(),
            },
        )
        .unwrap();
    let id = c.id.clone();
    rt.spawn_workspace_job(job.clone(), move |rt, cancel| async move {
        CourseEngine::new(&rt)
            .analyze_all(&id, &grant, || Ok(config()), &worker(), cancel)
            .await?;
        Ok((JobResult::default(), None))
    });
    let result = finished(&rt, &c.id, &job.id).await;
    assert_eq!(result.state, JobState::Completed, "{:?}", result.error);
    let c = rt.store.get(&c.id).unwrap();
    let e = CourseEngine::new(&rt);
    let syllabus = e.plan_get(&c.id).unwrap().syllabus.unwrap();
    assert_eq!(e.coverage_get(&c.id, c.revision, 0, 100).unwrap().total, 1);
    let approval = e
        .plan_approve(
            &c.id,
            c.revision,
            &c.fingerprint,
            &provider.config_fingerprint,
            Budget {
                currency: "USD".into(),
                limit_micros: 0,
            },
            pricing,
        )
        .unwrap();
    assert_ne!(rt.detail(&c.id).unwrap().state, "ready");
    let job = rt
        .store
        .start_job(
            &c.id,
            approval.revision,
            "generation",
            Some(approval.id.clone()),
            JobAction::Generation {
                approval_id: approval.id.clone(),
            },
        )
        .unwrap();
    let id = c.id.clone();
    let a = approval.clone();
    rt.spawn_workspace_job(job.clone(), move |rt, cancel| async move {
        let output = CourseEngine::new(&rt)
            .generate_all(&id, a.revision, &a.id, || Ok(config()), &worker(), cancel)
            .await?;
        Ok((JobResult::default(), Some(output)))
    });
    let result = finished(&rt, &c.id, &job.id).await;
    assert_eq!(result.state, JobState::Completed, "{:?}", result.error);
    let detail = rt.detail(&c.id).unwrap();
    assert_eq!(detail.state, "ready");
    let output = detail.outputs.unwrap();
    assert!(output.assets.iter().all(|a| !matches!(
        a.role,
        AssetRole::Video | AssetRole::Captions | AssetRole::Transcript
    )));
    let lesson_id = syllabus.lessons[0].id.clone();
    let view = CourseEngine::new(&rt)
        .lesson_get(&c.id, approval.revision, &lesson_id)
        .unwrap();
    assert!(view.lesson.citations.iter().any(|c| c
        .quote
        .as_ref()
        .is_some_and(|q| q.contains("Late sentinel"))));
    let (_, _, _, evidence) = rt.export_snapshot(&c.id).unwrap();
    assert_eq!(evidence[0].source_title, "Retained fixture");
    let parent = dir.path().canonicalize().unwrap().join("exports");
    std::fs::create_dir(&parent).unwrap();
    std::fs::write(parent.join("personal.txt"), "must survive").unwrap();
    let result = rt
        .export_to_directory(&c.id, approval.revision, &parent, false, false)
        .unwrap();
    let destination = parent.join(format!("course-{}-r{}", c.id, approval.revision));
    assert!(destination.join("index.html").is_file());
    assert!(!result.directory_label.contains('/'));
    assert_eq!(
        std::fs::read_to_string(parent.join("personal.txt")).unwrap(),
        "must survive"
    );
    assert!(rt
        .export_to_directory(&c.id, approval.revision, &parent, false, false)
        .is_err());
    rt.export_to_directory(&c.id, approval.revision, &parent, true, false)
        .unwrap();
    rt.store
        .save_reading_progress(
            &c.id,
            approval.revision,
            ManualProgress {
                revision: approval.revision,
                last_lesson_id: Some(lesson_id.clone()),
                position: 0.5,
                completed_lesson_ids: vec![lesson_id],
            },
        )
        .unwrap();
    // Let the detached coordinator drop its ownership guard before reopening.
    tokio::task::yield_now().await;
    drop(rt);
    let rt = CourseRuntime::open(conn, &path).unwrap();
    let detail = rt.detail(&c.id).unwrap();
    assert_eq!(detail.state, "ready");
    assert_eq!(detail.progress.position, 0.5);
}
