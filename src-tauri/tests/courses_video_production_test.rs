//! Actual engine/worker/SQLite/assets with retained licensed synthetic MP4 and MOCKED tools/provider.
#![cfg(target_os = "macos")]
use ccie_terminal_lib::courses::{engine::*, runtime::CourseRuntime, store::*, worker::*};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc};
fn provider() -> ProviderConfig {
    ProviderConfig {
        provider: "vllm".into(),
        model: "fixture".into(),
        api_key: None,
        base_url: Some("http://localhost:8000/v1".into()),
    }
}
struct Restore(Option<std::ffi::OsString>);
impl Drop for Restore {
    fn drop(&mut self) {
        if let Some(value) = &self.0 {
            std::env::set_var("CCIE_COURSE_MEDIA_CONFIG", value);
        } else {
            std::env::remove_var("CCIE_COURSE_MEDIA_CONFIG");
        }
    }
}
#[tokio::test]
#[ignore = "Explicit retained licensed synthetic fixture via COURSE_RETAINED_MP4; no real tools/provider calls"]
async fn selected_video_completes_all_bound_roles_and_replay_is_read_only() {
    let fixture = PathBuf::from(std::env::var("COURSE_RETAINED_MP4").expect("retained fixture"));
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("db");
    let rt = CourseRuntime::open(
        Arc::new(Mutex::new(
            ccie_terminal_lib::db::open_and_migrate(&db).unwrap(),
        )),
        &db,
    )
    .unwrap();
    let e = CourseEngine::new(&rt);
    let c = rt
        .store
        .create(
            "Synthetic",
            Intake {
                baseline: "new".into(),
                goals: "understand VLANs".into(),
                study_minutes: 20,
                mode: CoverageMode::Full,
                generate_videos: true,
            },
        )
        .unwrap();
    let source = rt
        .store
        .attach_source(
            &c.id,
            c.revision,
            SourceDraft {
                title: "Synthetic source".into(),
                kind: SourceKind::Txt,
                origin: SourceOrigin::Local {
                    display_name: "fixture.txt".into(),
                },
                sha256: "a".repeat(64),
                bytes: 25,
                extractor_version: "fixture".into(),
                warnings: vec![],
            },
            vec![SourceSection {
                ordinal: 0,
                locator: Locator::Lines { start: 1, end: 1 },
                status: SectionStatus::Ready,
                text: "VLANs separate broadcasts.".into(),
            }],
        )
        .unwrap();
    let c = rt.store.get(&c.id).unwrap();
    let evidence = source.evidence_id(0);
    let p = public_provider(&provider()).unwrap();
    let disclosure = rt
        .store
        .analysis_disclosure(&c.id, c.revision, p.clone())
        .unwrap();
    let pricing = PricingPolicy::NoProviderCharge {
        currency: "USD".into(),
        provenance: "boundary mocks; no provider charge".into(),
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
    let batch = e
        .publish_json(&AnalysisBatch {
            schema_version: 1,
            batch_id: "batch".into(),
            input_evidence_ids: vec![evidence.clone()],
            summaries: vec![AnalysisSummary {
                evidence_id: evidence.clone(),
                summary: "VLAN separation".into(),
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
            prompt_version: "fixture".into(),
        })
        .unwrap();
    e.record_analysis(&c.id, c.revision, &grant, &manifest, &["lesson".into()])
        .unwrap();
    let price = PriceEstimate {
        currency: None,
        estimated_micros: None,
        maximum_micros: None,
        basis: "local fixtures".into(),
        known: false,
    };
    let syllabus = Syllabus {
        schema_version: 1,
        title: "Synthetic".into(),
        source_fingerprint: disclosure.source_fingerprint,
        analysis_manifest: manifest,
        coverage,
        lessons: vec![LessonPlan {
            id: "lesson".into(),
            title: "VLAN".into(),
            objectives: vec!["Understand separation".into()],
            prerequisites: vec![],
            study_minutes: 20,
            evidence_ids: vec![evidence.clone()],
            video: VideoSelection {
                selected: true,
                rationale: Some("process illustration".into()),
                estimated_seconds: Some(11),
                estimate: price.clone(),
            },
        }],
        exclusions: vec![],
        conflicts: vec![],
        provider: p.clone(),
        production_estimate: price,
        prompt_version: "fixture".into(),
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
    let mut tools = serde_json::Map::new();
    for name in ["say", "afconvert", "ffmpeg", "font"] {
        let path = if name == "say" || name == "afconvert" {
            PathBuf::from(format!("/usr/bin/{name}"))
        } else {
            use std::os::unix::fs::PermissionsExt;
            let path = temp.path().join(name);
            std::fs::write(&path, b"boundary fixture; never executed").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            path.canonicalize().unwrap()
        };
        tools.insert(name.into(),serde_json::json!({"path":path,"sha256":hex::encode(Sha256::digest(std::fs::read(&path).unwrap()))}));
    }
    let _restore = Restore(std::env::var_os("CCIE_COURSE_MEDIA_CONFIG"));
    std::env::set_var(
        "CCIE_COURSE_MEDIA_CONFIG",
        serde_json::json!({"tools":tools,"voice":"Samantha","license_acknowledged":true})
            .to_string(),
    );
    let source_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/src");
    let script = format!(
        r#"
import sys,json,wave,shutil
from pathlib import Path
sys.path.insert(0,{source_root:?})
from ccie_sidecar.courses import media,worker
from ccie_sidecar.courses import provider
calls=Path({calls:?})
def run(argv,cwd,timeout):
 with calls.open('a') as f: f.write(Path(argv[0]).name+'\n')
 name=Path(argv[0]).name
 if name=='say': Path(cwd,'speech.aiff').write_bytes(b'fixture')
 elif name=='afconvert':
  with wave.open(str(Path(cwd,'audio.wav')),'wb') as w:
   w.setparams((1,2,24000,0,'NONE','fixture'));w.writeframes(b'\x01\x01'*250800)
 elif 'null' not in argv: shutil.copyfile({fixture:?},Path(cwd,argv[-1]))
media.render_selected.__defaults__=(run,)
def complete(config,prompt):
 if prompt.startswith('Check EVERY'): content={{'supported':True,'issues':[]}}
 else:
  cite=[{{'evidence_id':{evidence:?},'quote':'VLANs separate broadcasts.'}}]
  content={{'explanation_markdown':'VLANs separate broadcasts.','worked_examples':[{{'title':'Two groups','hypothetical':True,'steps':['Separate the two groups.'],'result':'Distinct broadcast domains.','citations':cite}}],
   'misconceptions':['A VLAN is not encryption.'],'diagrams':[],'citations':cite,'conflicts':[],'limitations':[]}}
 return {{'content':json.dumps(content),'usage':{{'input_tokens':1,'output_tokens':1,'provider_request_id':None}},'finish_reason':'stop'}}
provider.complete=complete
worker.main()
"#,
        source_root = source_root.to_str().unwrap(),
        calls = temp.path().join("tool-calls").to_str().unwrap(),
        fixture = fixture.to_str().unwrap(),
        evidence = evidence
    );
    let python = std::env::var_os("COURSE_TEST_PYTHON")
        .map(PathBuf::from)
        .expect("trusted Python >=3.11");
    let worker = WorkerSupervisor::trusted_script(python, script).unwrap();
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
        .unwrap();
    assert_eq!(output.validation.state, ValidationState::Passed);
    assert!(output.missing_outputs.is_empty());
    assert_eq!(
        output
            .assets
            .iter()
            .filter(|a| a.lesson_id.as_deref() == Some("lesson"))
            .count(),
        4
    );
    let view = e.lesson_get(&c.id, a.revision, "lesson").unwrap();
    let media = view.media.unwrap();
    ccie_terminal_lib::courses::media::validate_output(&rt.assets, &media).unwrap();
    assert_eq!(
        rt.store
            .get_task(&c.id, &media_task_key("lesson"))
            .unwrap()
            .status,
        TaskStatus::Completed
    );
    let calls = std::fs::read_to_string(temp.path().join("tool-calls")).unwrap();
    assert_eq!(calls.lines().count(), 6);
    assert!(e
        .generate_all(
            &c.id,
            a.revision,
            &a.id,
            || Ok(provider()),
            &worker,
            ProbeCancellation::new()
        )
        .await
        .unwrap()
        .missing_outputs
        .is_empty());
    assert_eq!(
        std::fs::read_to_string(temp.path().join("tool-calls")).unwrap(),
        calls
    );
    assert_eq!(rt.detail(&c.id).unwrap().state, "ready");
    let caption_path =
        PathBuf::from(format!("{}.courses-assets", db.display())).join(&media.captions.sha256);
    std::fs::remove_file(caption_path).unwrap();
    assert_ne!(
        rt.detail(&c.id).unwrap().state,
        "ready",
        "required captions gate authoritative readiness"
    );
    assert_eq!(
        std::fs::read_to_string(temp.path().join("tool-calls")).unwrap(),
        calls,
        "getters never repair/generate media"
    );
}
