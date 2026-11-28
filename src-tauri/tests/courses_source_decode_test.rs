#![cfg(unix)]
use ccie_terminal_lib::courses::{
    artifacts::Artifact,
    runtime::CourseRuntime,
    sources::{detect_source_kind, CourseSources},
    store::{CoverageMode, Intake, Locator, SourceKind, SourceQuality},
    worker::{ProbeCancellation, WorkerSupervisor},
};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc, time::Duration};

#[test]
fn direct_media_requires_matching_magic_and_mime() {
    assert_eq!(
        detect_source_kind(
            b"ID3\x04\0\0\0\0\0\0",
            Some("audio/mpeg"),
            "https://example.com/file.mp3"
        )
        .unwrap(),
        SourceKind::Audio
    );
    assert_eq!(
        detect_source_kind(
            b"\0\0\0\x20ftypisom",
            Some("video/mp4"),
            "https://example.com/file.mp4"
        )
        .unwrap(),
        SourceKind::Video
    );
    assert_eq!(
        detect_source_kind(
            b"RIFF\0\0\0\0WAVE",
            Some("audio/wav"),
            "https://example.com/file.wav"
        )
        .unwrap(),
        SourceKind::Audio
    );
    assert!(detect_source_kind(
        b"#EXTM3U",
        Some("audio/mpeg"),
        "https://example.com/file.mp3"
    )
    .is_err());
    assert!(
        detect_source_kind(
            b"\0\0\0\x20ftypisom",
            Some("text/html"),
            "https://example.com/file.mp4"
        )
        .unwrap()
            == SourceKind::Html
    );
    assert!(detect_source_kind(
        b"ID3\x04\0\0\0\0\0\0",
        Some("application/octet-stream"),
        "https://example.com/file.mp3"
    )
    .is_err());
}

fn runtime(path: &std::path::Path) -> Arc<CourseRuntime> {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    for sql in [
        include_str!("../migrations/V0102__courses.sql"),
        include_str!("../migrations/V0103__course_execution.sql"),
        include_str!("../migrations/V0104__course_sources.sql"),
        include_str!("../migrations/V0105__course_crawls.sql"),
        include_str!("../migrations/V0106__course_analysis_progress.sql"),
        include_str!("../migrations/V0107__course_workspace_jobs.sql"),
    ] {
        conn.execute_batch(sql).unwrap();
    }
    Arc::new(CourseRuntime::open(Arc::new(Mutex::new(conn)), path).unwrap())
}
fn python() -> PathBuf {
    std::env::var_os("COURSE_TEST_PYTHON")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/bin/python3"))
}
fn decoder(config: String) -> WorkerSupervisor {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/src");
    WorkerSupervisor::trusted_script(python(), format!("import sys,runpy;sys.path.insert(0,{});runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')", serde_json::to_string(&source).unwrap())).unwrap().with_source_decoder(config).unwrap()
}
fn asr() -> WorkerSupervisor {
    if let (Some(executable), Some(model)) = (
        std::env::var_os("COURSES_AUDIO_TEST_EXECUTABLE"),
        std::env::var_os("COURSES_AUDIO_TEST_MODEL"),
    ) {
        return WorkerSupervisor::native_audio(executable.into(), model.into()).unwrap();
    }
    // Controlled native-ASR boundary stand-in: validates exact decoded WAV/hash,
    // emits the existing protocol; no model download/inference in this test.
    WorkerSupervisor::trusted_script(python(), r#"import sys,json,os,hashlib,wave
r=json.loads(sys.stdin.readline())
f=os.fdopen(os.dup(int(os.environ['CCIE_COURSE_INPUT_FD'])),'rb')
b=f.read();assert b[:4]==b'RIFF' and hashlib.sha256(b).hexdigest()==r['source']['sha256']
assert r['source']['kind']=='audio'
f.seek(0)
w=wave.open(f,'rb');assert w.getparams()[:3]==(1,2,16000)
ms=(w.getnframes()*1000+15999)//16000
row={'ordinal':0,'locator':{'kind':'time','start_ms':0,'end_ms':ms},'status':'ready','text':'Evidence'}
o=os.fdopen(os.dup(int(os.environ['CCIE_COURSE_OUTPUT_FD'])),'wb');o.write((json.dumps(row)+'\n').encode());o.close()
print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],type='completed',result=dict(sections=1,text_bytes=8,no_text=0,units=ms,warnings=['machine_transcript'],extractor_version='whisper-base-en-pcm16-16k-v1:a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002'))))
"#.into()).unwrap()
}

#[tokio::test]
async fn decoder_unavailable_is_visible_and_never_attaches_source() {
    let dir = tempfile::tempdir().unwrap();
    let rt = runtime(&dir.path().join("courses.db"));
    let c = rt
        .store
        .create(
            "Unavailable",
            Intake {
                baseline: String::new(),
                goals: "Evidence".into(),
                study_minutes: 30,
                mode: CoverageMode::Concise,
                generate_videos: false,
            },
        )
        .unwrap();
    let path = dir.path().join("source.mp3");
    std::fs::write(&path, b"ID3\x04\0\0\0\0\0\0").unwrap();
    let result = CourseSources::new(rt.clone(), asr())
        .import_file(
            &c.id,
            "Audio",
            SourceKind::Audio,
            &path,
            Duration::from_secs(5),
            ProbeCancellation::new(),
        )
        .await;
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("Trusted source decoder configuration is unavailable"));
    assert!(rt.store.list_sources(&c.id).unwrap().is_empty());
}

#[tokio::test]
async fn revision_change_during_decode_stops_before_asr_and_attachment() {
    let dir = tempfile::tempdir().unwrap();
    let rt = runtime(&dir.path().join("courses.db"));
    let c = rt
        .store
        .create(
            "Revision binding",
            Intake {
                baseline: String::new(),
                goals: "Evidence".into(),
                study_minutes: 30,
                mode: CoverageMode::Concise,
                generate_videos: false,
            },
        )
        .unwrap();
    let path = dir.path().join("source.mp3");
    std::fs::write(&path, b"ID3\x04\0\0\0\0\0\0").unwrap();
    let marker = dir.path().join("decoding");
    let script = format!(
        r#"import sys,json,os,time,hashlib,wave
r=json.loads(sys.stdin.readline())
open({},'w').close()
time.sleep(0.3)
f=os.fdopen(os.dup(int(os.environ['CCIE_COURSE_OUTPUT_FD'])),'wb')
w=wave.open(f,'wb');w.setparams((1,2,16000,1600,'NONE','not compressed'));w.writeframes(b'\x01\x00'*1600);w.close();f.close()
f=os.fdopen(os.dup(int(os.environ['CCIE_COURSE_OUTPUT_FD'])),'rb');f.seek(0);b=f.read()
print(json.dumps(dict(protocol=1,job_id=r['job_id'],task_id=r['task_id'],attempt=r['attempt'],type='completed',result=dict(sha256=hashlib.sha256(b).hexdigest(),bytes=len(b),extractor_version='source-decode-v1-mp3-aac-pcm16-mono16k-600s:'+('0'*64)))))
"#,
        serde_json::to_string(&marker).unwrap()
    );
    let decoder = WorkerSupervisor::trusted_script(python(), script)
        .unwrap()
        .with_source_decoder(
            serde_json::json!({"ffmpeg":{"path":"/not-executed","sha256":"0".repeat(64)}})
                .to_string(),
        )
        .unwrap();
    let importer = CourseSources::new(rt.clone(), asr()).with_source_decoder(decoder);
    let id = c.id.clone();
    let task = tokio::spawn(async move {
        importer
            .import_file(
                &id,
                "Audio",
                SourceKind::Audio,
                &path,
                Duration::from_secs(5),
                ProbeCancellation::new(),
            )
            .await
    });
    for _ in 0..100 {
        if marker.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(marker.exists(), "decoder never reached controlled boundary");
    rt.store
        .save_plan(&c.id, c.intake, serde_json::json!({"revised":true}))
        .unwrap();
    let error = task.await.unwrap().unwrap_err().to_string();
    assert!(
        error.contains("revision changed before source transcription"),
        "{error}"
    );
    assert!(rt.store.list_sources(&c.id).unwrap().is_empty());
}

#[tokio::test]
#[ignore = "requires explicitly provisioned disposable evaluator FFmpeg; no production dependency"]
async fn mp3_and_mp4_import_preserve_originals_and_timestamped_partial_evidence() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_owned();
    let ffmpeg = root.join(".course-evaluation-20261118/tools/ffmpeg");
    let tool_hash = format!("{:x}", Sha256::digest(std::fs::read(&ffmpeg).unwrap()));
    let config = serde_json::json!({"ffmpeg":{"path":ffmpeg,"sha256":tool_hash}}).to_string();
    let dir = tempfile::tempdir().unwrap();
    let rt = runtime(&dir.path().join("courses.db"));
    let c = rt
        .store
        .create(
            "Media source",
            Intake {
                baseline: String::new(),
                goals: "Evidence".into(),
                study_minutes: 30,
                mode: CoverageMode::Concise,
                generate_videos: false,
            },
        )
        .unwrap();
    let importer = CourseSources::new(rt.clone(), asr()).with_source_decoder(decoder(config));
    for (kind, extension, codec) in [
        (SourceKind::Audio, "mp3", "libmp3lame"),
        (SourceKind::Video, "mp4", "aac"),
    ] {
        let path = dir.path().join(format!("source.{extension}"));
        let mut command = std::process::Command::new(&ffmpeg);
        command.args(["-nostdin", "-v", "error"]);
        let native_fixture = std::env::var_os("COURSES_AUDIO_TEST_WAV");
        if let Some(wav) = &native_fixture {
            command.arg("-i").arg(wav);
        } else {
            command.args(["-f", "lavfi", "-i", "sine=frequency=440:duration=0.25"]);
        }
        if kind == SourceKind::Video {
            command.args([
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=64x64:r=10:d=30",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-shortest",
                "-t",
                if native_fixture.is_some() {
                    "30"
                } else {
                    "0.25"
                },
            ]);
        }
        assert!(command
            .args(["-c:a", codec])
            .arg(&path)
            .status()
            .unwrap()
            .success());
        let original = std::fs::read(&path).unwrap();
        let hash = format!("{:x}", Sha256::digest(&original));
        let before_revision = rt.store.get(&c.id).unwrap().revision;
        let source = importer
            .import_file(
                &c.id,
                "Evidence",
                kind.clone(),
                &path,
                Duration::from_secs(30),
                ProbeCancellation::new(),
            )
            .await
            .unwrap();
        assert_eq!(source.metadata.sha256, hash);
        assert_eq!(source.metadata.bytes, original.len() as u64);
        assert_eq!(source.quality, SourceQuality::Partial);
        assert!(source
            .metadata
            .extractor_version
            .starts_with(if kind == SourceKind::Video {
                "video-transcript-only-v1:"
            } else {
                "source-audio-v1:"
            }));
        assert!(source.metadata.extractor_version.len() <= 128);
        rt.assets
            .verify(&Artifact {
                sha256: hash,
                bytes: original.len() as u64,
            })
            .unwrap();
        let rows = rt.store.get_source_sections(&source.id).unwrap();
        assert!(matches!(
            rows[0].locator,
            Locator::Time {
                start_ms: 0..=599_999,
                end_ms: 1..=600_000
            }
        ));
        println!("{extension}: {:?}: {}", rows[0].locator, rows[0].text);
        assert_eq!(rt.store.get(&c.id).unwrap().revision, before_revision + 1);
        assert!(!rt.store.get(&c.id).unwrap().intake.generate_videos);
    }
}
