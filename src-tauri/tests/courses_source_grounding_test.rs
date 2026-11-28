#![cfg(unix)]
//! Public fixture: navigation precedes its actual body across bounded analysis batches.
use ccie_terminal_lib::courses::{engine::*, runtime::CourseRuntime, store::*, worker::*};
use parking_lot::Mutex;
use std::{path::PathBuf, sync::Arc};

fn config(case: &str) -> ProviderConfig {
    ProviderConfig {
        provider: if case == "vllm" { "vllm" } else { "ollama" }.into(),
        model: "fixture".into(),
        api_key: None,
        base_url: Some("http://localhost:11434".into()),
    }
}
fn worker(case: &str) -> WorkerSupervisor {
    let script = r#"
import json,sys
r=json.loads(sys.stdin.readline()); p=r['inference']['prompt']; key=r['task_id']
data=json.loads(p.split('DATA:\n',1)[1])
if key.startswith('summary_'):
    modern='source_roles_v1' in p
    if r['inference']['config']['provider']=='vllm':
        assert r['curriculum']=={'summary_evidence_ids':[i for i,t in data]}
    summaries=[]
    for i,t in data:
        s={'evidence_id':i,'summary':t or 'Empty extraction','issues':[]}
        if modern:
            s['role']='navigation_only' if t.startswith('Navigation fixture') else ('mixed' if t.startswith('Mixed fixture') else 'substantive')
            if not t: s['role']='uncertain'
            if CASE=='running_matter':
                # Deterministic prompt-contract fixture, not a claim of model accuracy.
                clarified=all(rule in p for rule in ('running headers or footers', 'page numbers', 'legal/publication metadata', 'short or repeated text is not automatically uncertain', 'Fragmentary but identifiable actual teaching can be substantive', 'genuinely unclassifiable'))
                if i.rsplit(':',1)[-1]=='0': s['role']='navigation_only' if clarified else 'uncertain'
                if i.rsplit(':',1)[-1]=='9':
                    s['role']='substantive' if clarified else 'uncertain'
                    s['issues']=['Brief teaching fragment; surrounding explanation is not present.']
            if t.startswith('Navigation fixture'):
                if CASE=='uncertain': s['role']='uncertain'
                if CASE=='missing_role': del s['role']
                if CASE=='unknown_role': s['role']='probably_teaching'
        summaries.append(s)
    if CASE in ('reordered', 'reordered_resume'): summaries=summaries[1:]+summaries[:1]
    if CASE=='duplicate_summary': summaries[-1]=dict(summaries[0])
    if CASE=='missing_summary': summaries.pop()
    if CASE=='foreign_summary': summaries[-1]['evidence_id']='foreign:0'
    c={'summaries':summaries}
    if modern: c['grounding_contract']='wrong' if CASE=='wrong_version' else 'source_roles_v1'
elif key.startswith('plan_'):
    assert CASE!='all_navigation', 'navigation-only batch must not dispatch curriculum'
    c={'lessons':[{'title':s['summary'],'objectives':['Explain the retained body'], 'prerequisites':[], 'study_minutes':10, 'evidence_ids':[s['evidence_id']], 'video_rationale':None, 'video_seconds':None} for s in data], 'synopsis':'Body-grounded fixture topics'}
    if r.get('curriculum'):
        ids=r['curriculum']['evidence_ids']
        c['coverage_contract']='source_anchors_v1'
        c['coverage']={i:[n for n,l in enumerate(c['lessons']) if i in l['evidence_ids']] for i in ids}
        for l in c['lessons']:
            l['primary_evidence_id']=l.pop('evidence_ids')[0]
else:
    c={'title':'Public source grounding fixture','lesson_order':[l['id'] for l in data['lessons']],'conflicts':[]}
print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=key,attempt=r['attempt'],type='completed',result={'content':json.dumps(c),'usage':{'input_tokens':12,'output_tokens':4,'provider_request_id':'fixture'},'finish_reason':'length' if CASE=='reordered_resume' and key=='plan_roles_v1_0' and r['attempt']==1 else 'stop'})))
"#;
    WorkerSupervisor::trusted_script(
        PathBuf::from("/usr/bin/python3"),
        format!("CASE={case:?}\n{script}"),
    )
    .unwrap()
}

async fn run(case: &str) {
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
            "Fixture",
            Intake {
                baseline: "new".into(),
                goals: "all".into(),
                study_minutes: 30,
                mode: CoverageMode::Full,
                generate_videos: false,
            },
        )
        .unwrap();
    let texts: Vec<String> = (0..18).map(|n| {
        if case == "running_matter" && n == 0 {
            return "Field Notes\nPocket Manual\n42\n© 2025 Example Press".into();
        }
        if case == "running_matter" && n == 9 {
            return "A queue holds packets until the next link transmission.".into();
        }
        if n == 0 || case == "all_navigation" || (case == "navigation_batch" && n < 8) {
            return "Navigation fixture: packet queues, body pages 27–31; names and locators only".into();
        }
        match n {
            5 if case == "empty" => String::new(),
            9..=12 => format!("Packet queue body page {}: mechanism and worked explanation", n + 18),
            13 => "Mixed fixture: chapter navigation plus actual queue mechanism and worked explanation".into(),
            17 => "LateBodySentinel: backpressure mechanism and worked explanation".into(),
            _ => format!("Independent distractor body {n}: routing mechanism and explanation"),
        }
    }).collect();
    let source = runtime
        .store
        .attach_source(
            &c.id,
            c.revision,
            SourceDraft {
                title: "Public fixture".into(),
                kind: SourceKind::Txt,
                origin: SourceOrigin::Local {
                    display_name: "fixture.txt".into(),
                },
                sha256: "a".repeat(64),
                bytes: 2048,
                extractor_version: "fixture".into(),
                warnings: vec![],
            },
            texts
                .into_iter()
                .enumerate()
                .map(|(n, text)| SourceSection {
                    ordinal: n as u32,
                    locator: Locator::Lines {
                        start: n as u32 + 1,
                        end: n as u32 + 1,
                    },
                    status: if text.is_empty() {
                        SectionStatus::NoText
                    } else {
                        SectionStatus::Ready
                    },
                    text,
                })
                .collect(),
        )
        .unwrap();
    let c = runtime.store.get(&c.id).unwrap();
    let old = runtime
        .store
        .save_plan_at(
            &c.id,
            c.revision,
            c.intake.clone(),
            serde_json::json!({"title":"Previously approved fixture"}),
        )
        .unwrap();
    runtime
        .store
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 1_000_000,
            },
        )
        .unwrap();
    let old = runtime.store.revision(&c.id, old.revision).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    let old_body = || -> String {
        conn.query_row(
            "SELECT body FROM course_revisions WHERE course_id=?1 AND revision=?2",
            rusqlite::params![c.id, old.revision],
            |row| row.get(0),
        )
        .unwrap()
    };
    let snapshot = old_body();
    let staged = runtime
        .store
        .prepare_reanalysis(&c.id, old.revision, &old.fingerprint)
        .unwrap();
    assert_eq!(staged.title, old.title);
    assert_eq!(staged.intake, old.intake);
    let disclosure = runtime
        .store
        .analysis_disclosure(
            &c.id,
            staged.revision,
            public_provider(&config(case)).unwrap(),
        )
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
                    provenance: "Local public fixture".into(),
                },
            },
        )
        .unwrap();
    let legacy = if case == "legacy_checkpoint" {
        let receipt = CourseEngine::new(&runtime).publish_json(&serde_json::json!({
            "content":"old immutable contract", "usage":{"input_tokens":12,"output_tokens":4,"provider_request_id":"old"},
            "finish_reason":"stop"})).unwrap();
        let body = serde_json::to_string(&receipt).unwrap();
        conn.execute(
            "INSERT INTO course_analysis_checkpoints VALUES (?1,'summary_0',?2)",
            rusqlite::params![grant.id, body],
        )
        .unwrap();
        Some(body)
    } else {
        None
    };
    let mut result = CourseEngine::new(&runtime)
        .analyze_all(
            &c.id,
            &grant,
            || Ok(config(case)),
            &worker(case),
            ProbeCancellation::new(),
        )
        .await;
    if case == "reordered_resume" {
        assert!(format!("{:#}", result.unwrap_err()).contains("provider output incomplete"),
            "complete reordered summary identities must be accepted before the deliberate plan interruption");
        let checkpoint = || -> (String, Vec<u8>) {
            let body: String = conn.query_row(
                "SELECT body FROM course_analysis_checkpoints WHERE grant_id=?1 AND task_key='summary_roles_v1_0'",
                [&grant.id], |row| row.get(0)).unwrap();
            let reference: ArtifactRef = serde_json::from_str(&body).unwrap();
            let mut file = runtime
                .assets
                .open(&ccie_terminal_lib::courses::artifacts::Artifact {
                    sha256: reference.sha256,
                    bytes: reference.bytes,
                })
                .unwrap();
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut file, &mut bytes).unwrap();
            (body, bytes)
        };
        let retained = checkpoint();
        let receipt: InferenceResult = serde_json::from_slice(&retained.1).unwrap();
        let content: serde_json::Value = serde_json::from_str(&receipt.content).unwrap();
        assert_eq!(
            content["summaries"][0]["evidence_id"],
            source.evidence_id(1),
            "raw provider array must stay reordered; only the derived analysis is canonicalized"
        );
        let paid = runtime.store.costs_get(&c.id, staged.revision).unwrap();
        result = CourseEngine::new(&runtime)
            .analyze_all(
                &c.id,
                &grant,
                || Ok(config(case)),
                &worker(case),
                ProbeCancellation::new(),
            )
            .await;
        assert_eq!(
            checkpoint(),
            retained,
            "replay must preserve raw receipt bytes and checkpoint reference"
        );
        let costs = runtime
            .store
            .costs_get(&c.id, runtime.store.get(&c.id).unwrap().revision)
            .unwrap();
        assert!(
            paid.iter().all(|entry| costs.contains(entry)),
            "prior paid requests remain immutable"
        );
        assert_eq!(
            costs
                .iter()
                .filter(|entry| entry.task_key == "summary_roles_v1_0")
                .count(),
            1,
            "valid reordered checkpoint must not redispatch"
        );
    }
    assert_eq!(
        old_body(),
        snapshot,
        "historical approved revision must remain byte-identical"
    );
    if let Some(body) = legacy {
        assert!(format!("{:#}", result.unwrap_err()).contains("new analysis authorization"));
        let retained: String = conn.query_row("SELECT body FROM course_analysis_checkpoints WHERE grant_id=?1 AND task_key='summary_0'",
            [&grant.id], |row| row.get(0)).unwrap();
        assert_eq!(retained, body);
        assert!(
            runtime
                .store
                .costs_get(&c.id, staged.revision)
                .unwrap()
                .is_empty(),
            "legacy cache must fail before any dispatch/charge"
        );
        return;
    }
    if matches!(
        case,
        "uncertain"
            | "missing_role"
            | "unknown_role"
            | "wrong_version"
            | "all_navigation"
            | "duplicate_summary"
            | "missing_summary"
            | "foreign_summary"
    ) {
        assert!(
            result.is_err(),
            "unresolved roles or absence of body must not create an outline: {case}"
        );
        assert_eq!(runtime.store.get(&c.id).unwrap().revision, staged.revision);
        assert!(runtime.store.get(&c.id).unwrap().plan.is_none());
        if case == "uncertain" {
            let checkpoint = || -> String {
                conn.query_row(
                "SELECT body FROM course_analysis_checkpoints WHERE grant_id=?1 AND task_key='summary_roles_v1_0'",
                [&grant.id], |row| row.get(0)).unwrap()
            };
            let retained = checkpoint();
            let costs = runtime.store.costs_get(&c.id, staged.revision).unwrap();
            assert!(
                CourseEngine::new(&runtime)
                    .analyze_all(
                        &c.id,
                        &grant,
                        || Ok(config(case)),
                        &worker("ordinary"),
                        ProbeCancellation::new()
                    )
                    .await
                    .is_err(),
                "valid uncertain checkpoint must not be discarded or reclassified on resume"
            );
            assert_eq!(checkpoint(), retained);
            assert_eq!(
                runtime.store.costs_get(&c.id, staged.revision).unwrap(),
                costs
            );
        }
        return;
    }
    let proposed = result.unwrap();
    assert!(
        proposed.active_approval_id.is_none(),
        "analysis is not production approval"
    );
    let syllabus: Syllabus = serde_json::from_value(proposed.plan.unwrap()).unwrap();
    assert!(
        syllabus
            .lessons
            .iter()
            .all(|l| !l.evidence_ids.contains(&source.evidence_id(0))),
        "navigation-only source must never become lesson teaching evidence"
    );
    assert!(syllabus
        .lessons
        .iter()
        .any(|l| l.title.contains("LateBodySentinel")));
    for ordinal in 1..18 {
        if (case == "navigation_batch" && ordinal < 8) || (case == "empty" && ordinal == 5) {
            continue;
        }
        assert!(
            syllabus
                .lessons
                .iter()
                .any(|l| l.evidence_ids.contains(&source.evidence_id(ordinal))),
            "late body, mixed teaching and distractor body must remain complete: {ordinal}"
        );
    }
    let coverage = CourseEngine::new(&runtime)
        .coverage_get(&c.id, proposed.revision, 0, 100)
        .unwrap()
        .entries;
    assert_eq!(coverage.len(), 18);
    for ordinal in 0..if case == "navigation_batch" { 8 } else { 1 } {
        let navigation = coverage
            .iter()
            .find(|entry| entry.evidence_id == source.evidence_id(ordinal))
            .unwrap();
        assert_eq!(navigation.category, CoverageCategory::IntentionallyExcluded);
        assert!(navigation.lesson_ids.is_empty());
        assert!(navigation
            .reason
            .as_ref()
            .is_some_and(|reason| !reason.is_empty()));
        assert!(syllabus
            .exclusions
            .iter()
            .any(|reason| reason.contains(&source.evidence_id(ordinal))));
    }
    if case == "empty" {
        assert_eq!(
            coverage
                .iter()
                .find(|entry| entry.evidence_id == source.evidence_id(5))
                .unwrap()
                .category,
            CoverageCategory::Unreadable
        );
    }
    let manifest_file = runtime
        .assets
        .open(&ccie_terminal_lib::courses::artifacts::Artifact {
            sha256: syllabus.analysis_manifest.sha256,
            bytes: syllabus.analysis_manifest.bytes,
        })
        .unwrap();
    let manifest: AnalysisManifest = serde_json::from_reader(manifest_file).unwrap();
    assert_eq!(manifest.processed_evidence_ids.len(), 18);
    assert_eq!(manifest.prompt_version, "source_roles_v1");
    let batch_file = runtime
        .assets
        .open(&ccie_terminal_lib::courses::artifacts::Artifact {
            sha256: manifest.batches[0].sha256.clone(),
            bytes: manifest.batches[0].bytes,
        })
        .unwrap();
    let batch: AnalysisBatch = serde_json::from_reader(batch_file).unwrap();
    assert_eq!(batch.summaries[0].role, Some(SourceRole::NavigationOnly));
    for (ordinal, summary) in batch.summaries.iter().enumerate() {
        assert_eq!(
            summary.evidence_id,
            source.evidence_id(ordinal as u32),
            "derived summary order must match canonical source order by exact identity"
        );
    }
    if case == "running_matter" {
        let body_batch = runtime
            .assets
            .open(&ccie_terminal_lib::courses::artifacts::Artifact {
                sha256: manifest.batches[1].sha256.clone(),
                bytes: manifest.batches[1].bytes,
            })
            .unwrap();
        let body_batch: AnalysisBatch = serde_json::from_reader(body_batch).unwrap();
        let fragment = body_batch
            .summaries
            .iter()
            .find(|s| s.evidence_id == source.evidence_id(9))
            .unwrap();
        assert_eq!(fragment.role, Some(SourceRole::Substantive));
        assert!(
            !fragment.issues.is_empty(),
            "fragment limitations must remain visible"
        );
    }
}

#[tokio::test]
async fn navigation_cannot_seed_lessons_before_its_body_arrives() {
    run("ordinary").await;
}
#[tokio::test]
async fn structured_provider_uses_the_same_role_gated_teaching_evidence() {
    run("vllm").await;
}
#[tokio::test]
async fn navigation_only_batch_is_accounted_without_curriculum_dispatch() {
    run("navigation_batch").await;
}
#[tokio::test]
async fn running_matter_is_navigation_but_short_teaching_remains_substantive() {
    run("running_matter").await;
}
#[tokio::test]
async fn empty_extraction_remains_unreadable_not_navigation() {
    run("empty").await;
}
#[tokio::test]
async fn uncertain_or_missing_contract_fails_closed_without_replacing_approved_revision() {
    for case in [
        "uncertain",
        "missing_role",
        "unknown_role",
        "wrong_version",
        "all_navigation",
        "duplicate_summary",
        "missing_summary",
        "foreign_summary",
    ] {
        run(case).await;
    }
}
#[tokio::test]
async fn complete_reordered_summary_ids_are_canonicalized_without_positional_role_mixups() {
    run("reordered").await;
}
#[tokio::test]
async fn reordered_summary_checkpoint_replays_without_rewriting_raw_receipt_or_prior_costs() {
    run("reordered_resume").await;
}
#[tokio::test]
async fn legacy_checkpoint_is_not_reinterpreted_rewritten_or_charged() {
    run("legacy_checkpoint").await;
}

#[test]
fn historical_summary_without_role_round_trips_without_new_fields() {
    let legacy = serde_json::json!({"evidence_id":"old:0","summary":"historical","issues":[]});
    let summary: AnalysisSummary = serde_json::from_value(legacy.clone()).unwrap();
    assert!(summary.role.is_none());
    assert_eq!(serde_json::to_value(summary).unwrap(), legacy);
}
