//! Boundary mocks, not new MP4/tool execution proof.
#![cfg(unix)]
use crate::courses::media::*;
use crate::courses::{
    runtime::CourseRuntime,
    store::*,
    worker::{ProbeCancellation, WorkerSupervisor},
};
use anyhow::{ensure, Result};
use parking_lot::Mutex;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

fn runtime(path: &std::path::Path) -> CourseRuntime {
    CourseRuntime::open(
        Arc::new(Mutex::new(crate::db::open_and_migrate(path).unwrap())),
        path,
    )
    .unwrap()
}
fn prepare(rt: &CourseRuntime, enabled: bool, selected: bool) -> (Course, Task) {
    let intake = Intake {
        baseline: "new".into(),
        goals: "learn".into(),
        study_minutes: 20,
        mode: CoverageMode::Full,
        generate_videos: enabled,
    };
    let c = rt.store.create("Boundary", intake.clone()).unwrap();
    let reference = serde_json::json!({"sha256":"a".repeat(64),"bytes":1});
    let price = serde_json::json!({"currency":null,"estimated_micros":null,"maximum_micros":null,"basis":"fixture","known":false});
    let plan = serde_json::json!({"schema_version":1,"title":"Boundary","source_fingerprint":"a".repeat(64),
        "analysis_manifest":reference,"coverage":reference,"lessons":[{"id":"lesson","title":"Lesson","objectives":["Learn"],
        "prerequisites":[],"study_minutes":20,"evidence_ids":[],"video":{"selected":selected,"rationale":"teaching","estimated_seconds":10,"estimate":price}}],
        "exclusions":[],"conflicts":[],"provider":{"provider":"fixture","model":"fixture","destination":"https://example.com","config_fingerprint":"b".repeat(64)},
        "production_estimate":price,"prompt_version":"fixture"});
    let c = rt.store.save_plan(&c.id, intake, plan).unwrap();
    let a = rt
        .store
        .approve(
            &c.id,
            Budget {
                currency: "USD".into(),
                limit_micros: 0,
            },
        )
        .unwrap();
    let task = rt
        .store
        .begin_task(
            &c.id,
            &a.id,
            "media_lesson",
            if enabled {
                TaskKind::Media
            } else {
                TaskKind::Text
            },
        )
        .unwrap();
    (rt.store.get(&c.id).unwrap(), task)
}

#[test]
fn live_guard_rejects_off_unselected_superseded_cancelled_and_old_attempts() {
    for (enabled, selected) in [(false, false), (true, false), (true, true)] {
        let temp = tempfile::tempdir().unwrap();
        let rt = runtime(&temp.path().join("db"));
        let (c, task) = prepare(&rt, enabled, selected);
        let cancel = ProbeCancellation::new();
        let check = |task: &Task| {
            authorize_task(
                &rt.store,
                task,
                c.revision,
                &c.fingerprint,
                "lesson",
                &cancel,
            )
        };
        assert_eq!(check(&task).is_ok(), enabled && selected);
        if enabled && selected {
            rt.store
                .interrupt(
                    &c.id,
                    &task.approval_id,
                    &task.key,
                    task.attempt,
                    serde_json::json!({}),
                )
                .unwrap();
            assert!(check(&task).is_err());
            let retry = rt
                .store
                .resume(&c.id, &task.key, &task.approval_id)
                .unwrap();
            assert!(check(&retry).is_ok());
            assert!(check(&task).is_err(), "stale attempt must not launch");
            cancel.cancel();
            assert!(check(&retry).is_err());
            let fresh = ProbeCancellation::new();
            let mut intake = c.intake.clone();
            intake.generate_videos = false;
            rt.store
                .save_plan(&c.id, intake, c.plan.clone().unwrap())
                .unwrap();
            assert!(authorize_task(
                &rt.store,
                &retry,
                c.revision,
                &c.fingerprint,
                "lesson",
                &fresh
            )
            .is_err());
        }
    }
}
fn config() -> ToolConfig {
    // Not executed: the handshake fixture never requests executable authority.
    ToolConfig {
        tools: Default::default(),
        voice: "Samantha".into(),
        license_acknowledged: true,
    }
}
fn worker(script: &str) -> WorkerSupervisor {
    let python = std::env::var_os("COURSE_TEST_PYTHON")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            let output = std::process::Command::new("python3")
                .args([
                    "-I",
                    "-B",
                    "-c",
                    "import sys; assert sys.version_info >= (3, 11); print(sys.executable)",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "Set COURSE_TEST_PYTHON to trusted Python >=3.11"
            );
            std::path::PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
        });
    WorkerSupervisor::trusted_script(python, script.into()).unwrap()
}
fn media_tempdir() -> tempfile::TempDir {
    // Linux /tmp is world-writable, so it cannot anchor a trusted workspace.
    // Match media_stock_policy_tests: keep fixtures under the owned checkout.
    tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap()
}

#[test]
fn media_fixture_rejects_writable_ancestors_even_with_private_leaf() {
    use std::os::unix::fs::PermissionsExt;
    let temp = media_tempdir();
    let parent = temp.path().join("writable");
    std::fs::create_dir(&parent).unwrap();
    let leaf = tempfile::tempdir_in(&parent).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o777)).unwrap();
    let error = workspace(&leaf.path().join("media"), &"e".repeat(64)).unwrap_err();
    assert!(error.to_string().contains("Insecure trusted tool"));
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(workspace(&leaf.path().join("media"), &"e".repeat(64)).is_ok());
}

const HANDSHAKE: &str = r#"
import json,sys
r=json.loads(sys.stdin.readline())
e={k:r[k] for k in ('protocol','job_id','task_id','attempt')}
for n in range(1,4):
 print(json.dumps(dict(e,type='authorize',sequence=n)),flush=True)
 ack=json.loads(sys.stdin.readline())
 assert ack==dict(e,type='authorized',sequence=n)
print(json.dumps(dict(e,type='completed',result={'stages':3})),flush=True)
assert not sys.stdin.read()
"#;
#[tokio::test]
async fn each_stage_requires_fresh_parent_authorization_and_retry_starts_cleanly() {
    let temp = media_tempdir();
    let directory = workspace(&temp.path().join("media"), &"a".repeat(64)).unwrap();
    let calls = AtomicUsize::new(0);
    let authorize = || {
        let n = calls.fetch_add(1, Ordering::SeqCst);
        ensure!(n < 1, "revoked between stages");
        Ok(())
    };
    assert!(worker(HANDSHAKE)
        .render_media(
            "job",
            "media",
            1,
            &[],
            &directory,
            &config(),
            &authorize,
            ProbeCancellation::new()
        )
        .await
        .is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let calls = AtomicUsize::new(0);
    let authorize = || {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    };
    let result = worker(HANDSHAKE)
        .render_media(
            "job",
            "media",
            2,
            &[],
            &directory,
            &config(),
            &authorize,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(result["stages"], 3);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}
#[tokio::test]
async fn actual_python_media_bridge_authorizes_all_six_mocked_tool_boundaries() {
    use sha2::{Digest, Sha256};
    let temp = media_tempdir();
    let directory = workspace(&temp.path().join("media"), &"d".repeat(64)).unwrap();
    let mut config = config();
    for name in ["say", "afconvert", "ffmpeg", "font"] {
        let path = temp.path().join(name);
        std::fs::write(&path, name).unwrap();
        config.tools.insert(
            name.into(),
            TrustedTool {
                path,
                sha256: hex::encode(Sha256::digest(name.as_bytes())),
            },
        );
    }
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/src");
    let script = format!(
        r#"
import sys,json,wave,os,unittest
from pathlib import Path
sys.path.insert(0,{source:?})
sys.path.insert(0,str(Path({source:?}).parent/'tests/courses'))
from ccie_sidecar.courses import media,worker
from media_mock_fixture import bind_stock_fixture
# This bridge test mocks tool execution; only its stock OS trust boundary is simulated.
case=unittest.TestCase()
cfg=json.loads(os.environ['CCIE_COURSE_MEDIA_CONFIG'])
os.environ['CCIE_COURSE_MEDIA_CONFIG']=json.dumps(bind_stock_fixture(case,media,Path(cfg['tools']['say']['path']).parent,cfg['tools']))
def run(argv,cwd,timeout):
 name=Path(argv[0]).name
 if name=='say': Path(cwd,'speech.aiff').write_bytes(b'fixture')
 elif name=='afconvert':
  with wave.open(str(Path(cwd,'audio.wav')),'wb') as w:
   w.setparams((1,2,24000,0,'NONE','fixture'));w.writeframes(b'\x01\x01'*24000)
 elif 'null' not in argv: Path(cwd,argv[-1]).write_bytes(b'mock-not-an-MP4')
media.render_selected.__defaults__=(run,)
worker.main()
"#,
        source = source.to_str().unwrap()
    );
    let calls = AtomicUsize::new(0);
    let authorize = || {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    };
    let scenes = [Scene {
        title: "Lesson".into(),
        body: "Content".into(),
        narration: "Narration".into(),
    }];
    let worker = worker(&script);
    let result = worker
        .render_media(
            "job",
            "media",
            1,
            &scenes,
            &directory,
            &config,
            &authorize,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        8,
        "initial + six tool boundaries + final"
    );
    assert_eq!(result["duration_ms"], 1000);
    let video = output_file(&directory, "video.mp4").unwrap();
    assert_eq!(
        video.metadata().unwrap().len(),
        result["video"]["bytes"].as_u64().unwrap()
    );
    // A fresh process reuses on-disk stages, but still asks the parent at entry/exit.
    calls.store(0, Ordering::SeqCst);
    worker
        .render_media(
            "job",
            "media",
            2,
            &scenes,
            &directory,
            &config,
            &authorize,
            ProbeCancellation::new(),
        )
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
#[tokio::test]
async fn wrong_identity_or_sequence_never_reaches_authorization_callback() {
    let temp = media_tempdir();
    let directory = workspace(&temp.path().join("media"), &"b".repeat(64)).unwrap();
    for script in [
        HANDSHAKE.replace("sequence=n", "sequence=n+1"),
        HANDSHAKE.replace("sequence=n", "sequence=n,extra=True"),
        HANDSHAKE.replace(
            "print(json.dumps(dict(e,type='authorize',sequence=n)),flush=True)",
            r#"print(json.dumps(dict(e,type='authorize',sequence=n))[:-1]+',"sequence":1}',flush=True)"#,
        ),
        HANDSHAKE.replace(
            "dict(e,type='authorize'",
            "dict(e|{'attempt':99},type='authorize'",
        ),
    ] {
        let authorize = || -> Result<()> { panic!("unvalidated frame reached parent") };
        assert!(worker(&script)
            .render_media(
                "job",
                "media",
                1,
                &[],
                &directory,
                &config(),
                &authorize,
                ProbeCancellation::new()
            )
            .await
            .is_err());
    }
}
#[tokio::test]
async fn cancellation_while_waiting_for_stage_kills_owned_worker_and_allows_retry() {
    let temp = media_tempdir();
    let directory = workspace(&temp.path().join("media"), &"c".repeat(64)).unwrap();
    let calls = AtomicUsize::new(0);
    let cancel = ProbeCancellation::new();
    let authorize = || {
        calls.fetch_add(1, Ordering::SeqCst);
        cancel.cancel();
        Ok(())
    };
    let script = HANDSHAKE.replace(
        "ack=json.loads(sys.stdin.readline())",
        "ack=json.loads(sys.stdin.readline()); __import__('time').sleep(30)",
    );
    let start = std::time::Instant::now();
    assert!(worker(&script)
        .render_media(
            "job",
            "media",
            1,
            &[],
            &directory,
            &config(),
            &authorize,
            cancel.clone()
        )
        .await
        .is_err());
    assert!(start.elapsed().as_secs() < 5);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(worker(HANDSHAKE)
        .render_media(
            "job",
            "media",
            2,
            &[],
            &directory,
            &config(),
            &|| Ok(()),
            ProbeCancellation::new()
        )
        .await
        .is_ok());
}
