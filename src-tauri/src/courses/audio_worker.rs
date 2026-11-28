//! One-shot native child entrypoint; never run native transcription on the app thread.
use super::{
    audio,
    store::{Locator, SectionStatus, SourceSection},
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::PathBuf,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    path: PathBuf,
    kind: String,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    protocol: i32,
    job_id: String,
    task_id: String,
    attempt: i32,
    operation: String,
    source: Source,
    output_path: PathBuf,
}
fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

#[cfg(unix)]
fn files() -> Result<(File, File), ()> {
    use std::os::{
        fd::{FromRawFd, RawFd},
        unix::fs::MetadataExt,
    };
    fn descriptor(name: &str, access: i32) -> Result<File, ()> {
        let fd: RawFd = std::env::var(name)
            .map_err(|_| ())?
            .parse()
            .map_err(|_| ())?;
        if fd < 3 {
            return Err(());
        }
        // SAFETY: fcntl only queries/duplicates the supplied descriptor. We own only the duplicate.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || flags & libc::O_ACCMODE != access {
            return Err(());
        }
        let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
        if copy < 0 {
            return Err(());
        }
        Ok(unsafe { File::from_raw_fd(copy) })
    }
    let input = descriptor("CCIE_COURSE_INPUT_FD", libc::O_RDONLY)?;
    let output = descriptor("CCIE_COURSE_OUTPUT_FD", libc::O_RDWR)?;
    let a = input.metadata().map_err(|_| ())?;
    let b = output.metadata().map_err(|_| ())?;
    if !a.is_file()
        || !b.is_file()
        || b.len() != 0
        || a.uid() != unsafe { libc::geteuid() }
        || b.uid() != unsafe { libc::geteuid() }
        || (a.dev(), a.ino()) == (b.dev(), b.ino())
    {
        return Err(());
    }
    Ok((input, output))
}
#[cfg(not(unix))]
fn files() -> Result<(File, File), ()> {
    Err(())
}

#[cfg(unix)]
fn limits() -> Result<(), ()> {
    for (resource, bound) in [
        (libc::RLIMIT_CPU, 300),
        (libc::RLIMIT_FSIZE, 32 * 1024 * 1024),
        (libc::RLIMIT_CORE, 0),
    ] {
        let limit = libc::rlimit {
            rlim_cur: bound,
            rlim_max: bound,
        };
        // SAFETY: this isolated child lowers only its own resource limits.
        if unsafe { libc::setrlimit(resource, &limit) } != 0 {
            return Err(());
        }
    }
    Ok(())
}
#[cfg(not(unix))]
fn limits() -> Result<(), ()> {
    Err(())
}

fn extract(request: &Request) -> Result<Value, (&'static str, &'static str)> {
    let (input, mut output) = files().map_err(|_| ("file", "Invalid audio file capabilities"))?;
    let model = std::env::var_os("CCIE_COURSE_AUDIO_MODEL")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(("assets", "Verified local Whisper model is required"))?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    let model = options
        .open(model)
        .map_err(|_| ("assets", "Verified local Whisper model is required"))?;
    let transcript = audio::transcribe_wav(input, &request.source.sha256, model)
        .map_err(|e| (e.code(), e.message()))?;
    let count = transcript.segments.len();
    let mut text_bytes = 0usize;
    for (index, segment) in transcript.segments.into_iter().enumerate() {
        text_bytes += segment.text.len();
        let row = SourceSection {
            ordinal: index as u32,
            locator: Locator::Time {
                start_ms: segment.start_ms,
                end_ms: segment.end_ms,
            },
            status: SectionStatus::Ready,
            text: segment.text,
        };
        serde_json::to_writer(&mut output, &row)
            .map_err(|_| ("file", "Cannot write audio transcript"))?;
        output
            .write_all(b"\n")
            .map_err(|_| ("file", "Cannot write audio transcript"))?;
    }
    output
        .sync_all()
        .map_err(|_| ("file", "Cannot save audio transcript"))?;
    Ok(
        json!({"sections":count,"text_bytes":text_bytes,"no_text":0,"units":transcript.duration_ms,
        "warnings":["machine_transcript"],"extractor_version":transcript.extractor_version}),
    )
}

/// Entered only by the trusted executable's explicit --course-audio-worker mode.
/// Fixed diagnostics deliberately omit all source text, paths and native errors.
pub fn run() -> bool {
    if limits().is_err() {
        return false;
    }
    let mut bytes = Vec::new();
    if std::io::stdin()
        .take(65_537)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > 65_536
        || bytes.last() != Some(&b'\n')
        || bytes.iter().filter(|b| **b == b'\n').count() != 1
    {
        return false;
    }
    let Ok(r) = serde_json::from_slice::<Request>(&bytes) else {
        return false;
    };
    if r.protocol != 1
        || !valid_id(&r.job_id)
        || !valid_id(&r.task_id)
        || r.attempt <= 0
        || r.operation != "extract_audio"
        || r.source.kind != "audio"
        || !r.source.path.is_absolute()
        || !r.output_path.is_absolute()
        || r.source.sha256.len() != 64
        || !r.source.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return false;
    }
    // Stdin paths are protocol metadata only. files() is the sole source/output authority.
    let mut response =
        json!({"protocol":1,"job_id":r.job_id,"task_id":r.task_id,"attempt":r.attempt});
    match extract(&r) {
        Ok(result) => {
            response["type"] = json!("completed");
            response["result"] = result;
        }
        Err((code, message)) => {
            response["type"] = json!("error");
            response["error"] = json!({"code":code,"message":message});
        }
    }
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &response).is_ok()
        && stdout.write_all(b"\n").is_ok()
        && stdout.flush().is_ok()
}
