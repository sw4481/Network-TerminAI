//! Opt-in private local evaluation: real supervised renderer, deterministic free provider only.
#![cfg(target_os = "macos")]
use ccie_terminal_lib::courses::{
    engine::*, runtime::CourseRuntime, sources::CourseSources, store::*, worker::*,
};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc, time::Duration};
fn provider() -> ProviderConfig {
    ProviderConfig {
        provider: "vllm".into(),
        model: "deterministic-no-charge-fixture".into(),
        api_key: None,
        base_url: Some("http://localhost:8000/v1".into()),
    }
}
struct Restore(Option<std::ffi::OsString>);
impl Drop for Restore {
    fn drop(&mut self) {
        match &self.0 {
            Some(v) => std::env::set_var("CCIE_COURSE_MEDIA_CONFIG", v),
            None => std::env::remove_var("CCIE_COURSE_MEDIA_CONFIG"),
        }
    }
}
#[tokio::test]
#[ignore = "Requires explicitly approved COURSE_EVAL_TOOL_CONFIG, COURSE_VIDEO_PROOF and trusted COURSE_TEST_PYTHON; invokes real local tools"]
async fn fresh_narrated_video_through_engine_worker_and_export() {
    let proof = PathBuf::from(
        std::env::var_os("COURSE_VIDEO_PROOF").expect("exclusive evaluation output directory"),
    );
    std::fs::create_dir(&proof).unwrap();
    let proof = proof.canonicalize().unwrap();
    let config = std::fs::read_to_string(
        std::env::var_os("COURSE_EVAL_TOOL_CONFIG").expect("authorized private evaluation JSON"),
    )
    .unwrap();
    let _restore = Restore(std::env::var_os("CCIE_COURSE_MEDIA_CONFIG"));
    std::env::set_var("CCIE_COURSE_MEDIA_CONFIG", &config);
    ccie_terminal_lib::courses::media::ToolConfig::configured().unwrap();
    let db = proof.join("course.sqlite");
    let rt = Arc::new(
        CourseRuntime::open(
            Arc::new(Mutex::new(
                ccie_terminal_lib::db::open_and_migrate(&db).unwrap(),
            )),
            &db,
        )
        .unwrap(),
    );
    let source_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/src");
    let python =
        PathBuf::from(std::env::var_os("COURSE_TEST_PYTHON").expect("trusted Python >=3.11"));
    let import_script=format!("import sys\nsys.path.insert(0,{:?})\nfrom ccie_sidecar.courses import worker\nworker.main()\n",source_root.to_str().unwrap());
    let importer = WorkerSupervisor::trusted_script(python.clone(), import_script).unwrap();
    let e = CourseEngine::new(&rt);
    let c = rt
        .store
        .create(
            "Synthetic VLAN lesson",
            Intake {
                baseline: "new".into(),
                goals: "Understand VLAN broadcast separation".into(),
                study_minutes: 20,
                mode: CoverageMode::Full,
                generate_videos: true,
            },
        )
        .unwrap();
    let text = "VLANs separate broadcast domains. A VLAN is not encryption.\n";
    let source_path = proof.join("synthetic-lesson.txt");
    std::fs::write(&source_path, text).unwrap();
    let source = CourseSources::new(rt.clone(), importer)
        .import_file(
            &c.id,
            "Synthetic factual lesson",
            SourceKind::Txt,
            &source_path,
            Duration::from_secs(30),
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        source.metadata.sha256,
        hex::encode(Sha256::digest(text.as_bytes()))
    );
    let c = rt.store.get(&c.id).unwrap();
    let evidence = source.evidence_id(0);
    let p = public_provider(&provider()).unwrap();
    let disclosure = rt
        .store
        .analysis_disclosure(&c.id, c.revision, p.clone())
        .unwrap();
    let pricing = PricingPolicy::NoProviderCharge {
        currency: "USD".into(),
        provenance: "Deterministic local provider fixture; no network or inference charge".into(),
        acknowledged: true,
    };
    let grant = rt
        .store
        .save_analysis_grant(
            &disclosure,
            AnalysisAuthorization {
                source_fingerprint: disclosure.source_fingerprint.clone(),
                provider_fingerprint: p.config_fingerprint.clone(),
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
    // Explicit whole-analysis fixture; source import, hashes, approval and execution are real.
    let batch = e
        .publish_json(&AnalysisBatch {
            schema_version: 1,
            batch_id: "fixture-analysis".into(),
            input_evidence_ids: vec![evidence.clone()],
            summaries: vec![AnalysisSummary {
                evidence_id: evidence.clone(),
                summary: "VLAN broadcast separation".into(),
                role: None,
                issues: vec![],
            }],
            provider: p.clone(),
        })
        .unwrap();
    let coverage = e
        .publish_json(&vec![CoverageEntry {
            evidence_id: evidence.clone(),
            category: CoverageCategory::Included,
            lesson_ids: vec!["lesson".into()],
            reason: None,
        }])
        .unwrap();
    let manifest = e
        .publish_json(&AnalysisManifest {
            schema_version: 1,
            source_fingerprint: disclosure.source_fingerprint.clone(),
            batches: vec![batch],
            processed_evidence_ids: vec![evidence.clone()],
            coverage: coverage.clone(),
            complete: true,
            prompt_version: "explicit-fixture".into(),
        })
        .unwrap();
    e.record_analysis(&c.id, c.revision, &grant, &manifest, &["lesson".into()])
        .unwrap();
    let price = PriceEstimate {
        currency: None,
        estimated_micros: None,
        maximum_micros: None,
        basis: "local no-charge fixture".into(),
        known: false,
    };
    let syllabus = Syllabus {
        schema_version: 1,
        title: "VLAN broadcast separation".into(),
        source_fingerprint: disclosure.source_fingerprint,
        analysis_manifest: manifest,
        coverage,
        lessons: vec![LessonPlan {
            id: "lesson".into(),
            title: "VLAN broadcast separation".into(),
            objectives: vec!["Understand separation".into()],
            prerequisites: vec![],
            study_minutes: 20,
            evidence_ids: vec![evidence.clone()],
            video: VideoSelection {
                selected: true,
                rationale: Some("Narrated factual example".into()),
                estimated_seconds: Some(30),
                estimate: price.clone(),
            },
        }],
        exclusions: vec![],
        conflicts: vec![],
        provider: p.clone(),
        production_estimate: price,
        prompt_version: "explicit-fixture".into(),
    };
    let c = e.plan_save(&c.id, c.revision, c.intake, syllabus).unwrap();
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
            pricing,
        )
        .unwrap();
    let script = format!(
        r#"
import sys,json
from pathlib import Path
sys.path.insert(0,{source_root:?})
from ccie_sidecar.courses import worker,provider
calls=Path({calls:?})
def complete(config,prompt):
 with calls.open('a') as f: f.write('provider-fixture\n')
 if prompt.startswith('Check EVERY'): content={{'supported':True,'issues':[]}}
 else:
  cite=[{{'evidence_id':{evidence:?},'quote':'VLANs separate broadcast domains.'}}]
  content={{'explanation_markdown':'VLANs separate broadcast domains.','worked_examples':[{{'title':'Two VLANs','hypothetical':True,'steps':['Place two groups in separate VLANs.'],'result':'The groups have distinct broadcast domains.','citations':cite}}],'misconceptions':['A VLAN is not encryption.'],'diagrams':[],'citations':cite,'conflicts':[],'limitations':[]}}
 return {{'content':json.dumps(content),'usage':{{'input_tokens':1,'output_tokens':1,'provider_request_id':None}},'finish_reason':'stop'}}
provider.complete=complete
worker.main()
"#,
        source_root = source_root.to_str().unwrap(),
        calls = proof.join("provider-fixture-calls.txt").to_str().unwrap(),
        evidence = evidence
    );
    let worker = WorkerSupervisor::trusted_script(python, script).unwrap();
    let started = std::time::Instant::now();
    let output = e
        .generate_all(
            &c.id,
            a.revision,
            &a.id,
            || Ok(provider()),
            &worker,
            ProbeCancellation::new(),
        )
        .await
        .unwrap_or_else(|error| {
            panic!(
                "Real video pipeline failed; retained proof at {}: {error:#}",
                proof.display()
            )
        });
    assert_eq!(
        output.validation.state,
        ValidationState::Passed,
        "{}",
        serde_json::to_string_pretty(&output).unwrap()
    );
    assert!(output.missing_outputs.is_empty());
    let view = e.lesson_get(&c.id, a.revision, "lesson").unwrap();
    let media = view.media.unwrap();
    ccie_terminal_lib::courses::media::validate_output(&rt.assets, &media).unwrap();
    assert_eq!((media.width, media.height), (1280, 720));
    assert!(media.duration_ms > 1000);
    for (name, reference) in [
        ("video.mp4", &media.video),
        ("captions.vtt", &media.captions),
        ("transcript.txt", &media.transcript),
    ] {
        std::fs::write(
            proof.join(name),
            ccie_terminal_lib::courses::media::read_asset(&rt.assets, reference).unwrap(),
        )
        .unwrap();
    }
    assert_eq!(rt.detail(&c.id).unwrap().state, "ready");
    assert_eq!(
        rt.store
            .get_task(&c.id, &media_task_key("lesson"))
            .unwrap()
            .status,
        TaskStatus::Completed
    );
    let export = proof.join("export");
    ccie_terminal_lib::courses::export::export_course_with_evidence(
        &rt.assets,
        &output,
        &[view.lesson],
        std::slice::from_ref(&media),
        &[ccie_terminal_lib::courses::export::ExportCitation {
            evidence_id: evidence,
            source_title: source.metadata.title,
            locator: Locator::Lines { start: 1, end: 1 },
            origin: source.metadata.origin,
            warnings: source.metadata.warnings,
        }],
        &export,
        false,
        false,
    )
    .unwrap();
    let lesson_html = std::fs::read_to_string(export.join("lesson-001.html")).unwrap();
    assert!(lesson_html.contains("src=\"data:text/vtt;charset=utf-8,%57%45%42%56%54%54"));
    assert!(lesson_html.contains("href=\"lesson-001.vtt\""));
    assert!(lesson_html.contains("media-src 'self' data:"));
    assert!(lesson_html.contains("default-src 'none'"));
    assert!(!lesson_html.contains("<script"));
    // Replay may reread provider configuration but cannot dispatch any worker/tool.
    let replay_worker = WorkerSupervisor::trusted_script(
        PathBuf::from(std::env::var_os("COURSE_TEST_PYTHON").unwrap()),
        "raise RuntimeError('replay launched a worker')".into(),
    )
    .unwrap();
    let before = std::fs::read(proof.join("provider-fixture-calls.txt")).unwrap();
    assert!(e
        .generate_all(
            &c.id,
            a.revision,
            &a.id,
            || Ok(provider()),
            &replay_worker,
            ProbeCancellation::new()
        )
        .await
        .unwrap()
        .missing_outputs
        .is_empty());
    assert_eq!(
        before,
        std::fs::read(proof.join("provider-fixture-calls.txt")).unwrap()
    );
    std::fs::write(proof.join("metrics.json"),serde_json::to_vec_pretty(&serde_json::json!({"elapsed_seconds":started.elapsed().as_secs_f64(),"media":media,"course_id":c.id,"revision":a.revision,"approval_id":a.id,"actual":"TXT import, Rust engine/SQLite/approval/supervisor, Python renderer, root-only verified stock say/afconvert and private FFmpeg/font snapshots, MP4 validation and export","fixture":"whole analysis, syllabus and provider.complete only; no paid inference","replay":"no provider or worker dispatch"})).unwrap()).unwrap();
    println!("REAL_VIDEO_PROOF={}", proof.display());
}
