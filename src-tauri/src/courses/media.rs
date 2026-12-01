//! Fixed local-media contract and explicit operator-only local tool configuration.
use super::{
    artifacts::ArtifactStore,
    engine::{MediaOutput, Syllabus},
    store::Intake,
};
use anyhow::{ensure, Result};
use std::io::Read;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedTool {
    pub path: std::path::PathBuf,
    pub sha256: String,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolConfig {
    pub tools: std::collections::BTreeMap<String, TrustedTool>,
    pub voice: String,
    pub license_acknowledged: bool,
}
impl ToolConfig {
    /// Operator environment only. Never accepted by course IPC, source or model output.
    pub fn configured() -> Result<Self> {
        ensure!(cfg!(target_os = "macos"), "Local media requires macOS");
        let raw = std::env::var("CCIE_COURSE_MEDIA_CONFIG")?;
        ensure!(raw.len() <= 16384, "Media configuration exceeds limit");
        let config: Self = serde_json::from_str(&raw)?;
        config.verify()?;
        Ok(config)
    }
    pub fn fingerprint(&self) -> Result<String> {
        use sha2::{Digest, Sha256};
        Ok(hex::encode(Sha256::digest(serde_json::to_vec(self)?)))
    }
    pub fn verify(&self) -> Result<()> {
        ensure!(
            self.license_acknowledged && self.voice == "Samantha",
            "Acknowledge local tool/voice licenses"
        );
        ensure!(
            self.tools.keys().map(String::as_str).collect::<Vec<_>>()
                == ["afconvert", "ffmpeg", "font", "say"],
            "Configure all fixed media tools"
        );
        for (name, tool) in &self.tools {
            let path = tool
                .path
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("Invalid media path"))?;
            ensure!(
                tool.path.is_absolute()
                    && !path.chars().any(|c| "':,;[]\\\n\r".contains(c))
                    && !tool
                        .path
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir)),
                "Invalid trusted media path"
            );
            if name == "say" || name == "afconvert" {
                ensure!(
                    path == format!("/usr/bin/{name}"),
                    "Only stock macOS speech tools supported"
                );
            }
            #[cfg(unix)]
            let file =
                open_trusted_policy(&tool.path, false, name == "say" || name == "afconvert")?;
            #[cfg(not(unix))]
            let file = open_regular(&tool.path)?;
            let meta = file.metadata()?;
            ensure!(
                meta.len() > 0 && meta.len() <= 256 * 1024 * 1024,
                "Invalid media tool size"
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                ensure!(
                    name == "font" || meta.permissions().mode() & 0o111 != 0,
                    "Media tool is not executable"
                );
                ensure!(
                    meta.permissions().mode() & 0o022 == 0,
                    "Media tools must not be group/world writable"
                );
            }
            use sha2::{Digest, Sha256};
            let mut hash = Sha256::new();
            let count = std::io::copy(&mut file.take(256 * 1024 * 1024 + 1), &mut hash)?;
            ensure!(
                count == meta.len() && count <= 256 * 1024 * 1024,
                "Media tool changed size"
            );
            ensure!(
                hex::encode(hash.finalize()) == tool.sha256,
                "Trusted media tool hash changed"
            );
        }
        Ok(())
    }
}
/// Ancestors must be root/current-user owned, non-writable by other UIDs and not symlinks.
/// Current-UID/root malicious processes are outside this local tool trust boundary.
#[cfg(unix)]
fn open_trusted(path: &std::path::Path, directory: bool) -> Result<std::fs::File> {
    open_trusted_policy(path, directory, false)
}

/// Only fixed stock speech paths use root-only ancestors; user encoders still snapshot.
#[cfg(unix)]
fn open_trusted_policy(
    path: &std::path::Path,
    directory: bool,
    root_only: bool,
) -> Result<std::fs::File> {
    use std::os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    };
    ensure!(path.is_absolute(), "Trusted paths must be absolute");
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open("/")?;
    let check = |file: &std::fs::File, dir: bool| -> Result<()> {
        let meta = file.metadata()?;
        ensure!(
            (if dir {
                meta.is_dir()
            } else {
                meta.is_file() && meta.nlink() == 1
            }) && (meta.uid() == 0 || (!root_only && meta.uid() == unsafe { libc::geteuid() }))
                && meta.mode() & 0o022 == 0,
            "Insecure trusted tool ownership, links or ancestor permissions"
        );
        #[cfg(target_os = "macos")]
        verify_darwin_acl(file)?;
        Ok(())
    };
    check(&file, true)?;
    let mut components = path.components().peekable();
    while let Some(component) = components.next() {
        let std::path::Component::Normal(name) = component else {
            ensure!(
                component == std::path::Component::RootDir,
                "Invalid trusted path component"
            );
            continue;
        };
        let dir = components.peek().is_some() || directory;
        let name = std::ffi::CString::new(name.as_bytes())?;
        // SAFETY: anchored owned handles and one component; never follow an ancestor symlink.
        let fd = unsafe {
            libc::openat(
                file.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY
                    | libc::O_NOFOLLOW
                    | libc::O_NONBLOCK
                    | libc::O_CLOEXEC
                    | if dir { libc::O_DIRECTORY } else { 0 },
            )
        };
        ensure!(fd >= 0, "Cannot securely open trusted media path");
        file = unsafe { std::fs::File::from_raw_fd(fd) };
        check(&file, dir)?;
    }
    Ok(file)
}

#[cfg(target_os = "macos")]
fn verify_darwin_acl(file: &std::fs::File) -> Result<()> {
    use std::ffi::c_void;
    use std::os::fd::AsRawFd;
    // Darwin sys/acl.h: ACL_TYPE_EXTENDED=0x100, ALLOW=1, DENY=2.
    // Conservatively reject ALL allow ACEs, even ones that might only grant read.
    unsafe extern "C" {
        fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut c_void;
        fn acl_get_entry(
            acl: *mut c_void,
            entry: libc::c_int,
            result: *mut *mut c_void,
        ) -> libc::c_int;
        fn acl_get_tag_type(entry: *mut c_void, tag: *mut libc::c_int) -> libc::c_int;
        fn acl_free(acl: *mut c_void) -> libc::c_int;
    }
    struct Acl(*mut c_void);
    impl Drop for Acl {
        fn drop(&mut self) {
            unsafe {
                acl_free(self.0);
            }
        }
    }
    let raw = unsafe { acl_get_fd_np(file.as_raw_fd(), 0x100) };
    if raw.is_null() {
        // Darwin returns ENOENT for an absent extended ACL on an EXISTING open FD.
        // All other errors (including unsupported filesystems) fail closed.
        ensure!(
            std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT),
            "Cannot inspect trusted media ACL"
        );
        return Ok(());
    }
    let acl = Acl(raw);
    for index in 0..=169 {
        let mut entry = std::ptr::null_mut();
        if unsafe { acl_get_entry(acl.0, index, &mut entry) } != 0 {
            // Darwin reports EINVAL once the last entry (or empty ACL) is exhausted.
            ensure!(
                std::io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL),
                "Cannot inspect media ACL entry"
            );
            return Ok(());
        }
        let mut tag = 0;
        ensure!(
            unsafe { acl_get_tag_type(entry, &mut tag) } == 0 && tag == 2,
            "Trusted media paths cannot have extended allow ACL grants"
        );
    }
    anyhow::bail!("Trusted media ACL exceeds supported entry bound")
}

#[cfg(not(unix))]
fn open_regular(path: &std::path::Path) -> Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    let file = options.open(path)?;
    ensure!(file.metadata()?.is_file(), "Media requires a regular file");
    Ok(file)
}
#[cfg(unix)]
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rendered {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub voice: String,
    pub renderer_version: String,
    pub video: super::engine::ArtifactRef,
    pub captions: super::engine::ArtifactRef,
    pub transcript: super::engine::ArtifactRef,
}
#[cfg(unix)]
#[derive(serde::Serialize)]
pub(crate) struct Scene {
    pub title: String,
    pub body: String,
    pub narration: String,
}
/// Deterministic inert text only: no extra inference, executable diagrams or model filters.
#[cfg(unix)]
pub(crate) fn lesson_scenes(lesson: &super::engine::Lesson) -> Result<Vec<Scene>> {
    let mut text = lesson.explanation_markdown.clone();
    for example in &lesson.worked_examples {
        text.push_str(&format!(
            "\n{}\n{}\n{}",
            example.title,
            example.steps.join("\n"),
            example.result
        ));
    }
    for diagram in &lesson.diagrams {
        text.push_str(&format!("\n{}\n{}", diagram.title, diagram.body));
    }
    for item in lesson
        .misconceptions
        .iter()
        .chain(&lesson.conflicts)
        .chain(&lesson.limitations)
    {
        text.push_str(&format!("\n{item}"));
    }
    let text = text
        .replace('<', " less than ")
        .replace('>', " greater than ");
    let mut scenes = Vec::new();
    let mut chunk = String::new();
    for word in text.split_whitespace() {
        ensure!(
            word.len() <= 400,
            "Lesson contains text too wide for fixed slides"
        );
        if chunk.len() + word.len() + 1 > 400 {
            scenes.push(Scene {
                title: lesson.title.chars().take(60).collect(),
                body: chunk.clone(),
                narration: std::mem::take(&mut chunk),
            });
        }
        if !chunk.is_empty() {
            chunk.push(' ');
        }
        chunk.push_str(word);
    }
    if !chunk.is_empty() {
        scenes.push(Scene {
            title: lesson.title.chars().take(60).collect(),
            body: chunk.clone(),
            narration: chunk,
        });
    }
    ensure!(
        !scenes.is_empty() && scenes.len() <= 24,
        "Split lesson: fixed video supports at most 24 slides"
    );
    Ok(scenes)
}

#[cfg(unix)]
pub(crate) fn authorize_task(
    store: &super::store::CourseStore,
    task: &super::store::Task,
    revision: i64,
    fingerprint: &str,
    lesson_id: &str,
    cancel: &super::worker::ProbeCancellation,
) -> Result<()> {
    ensure!(
        !cancel.is_cancelled() && task.kind == super::store::TaskKind::Media,
        "Course media cancelled or wrong task kind"
    );
    let current = store.get(&task.course_id)?;
    ensure!(
        current.revision == revision
            && current.active_approval_id.as_deref() == Some(&task.approval_id)
            && current.fingerprint == fingerprint
            && current.intake.generate_videos,
        "Media approval superseded or videos off"
    );
    let active = store.approval(&task.approval_id)?;
    let plan: Syllabus = serde_json::from_value(active.plan)?;
    ensure!(
        active.course_id == task.course_id
            && active.revision == revision
            && active.fingerprint == fingerprint
            && active.intake.generate_videos
            && plan
                .lessons
                .iter()
                .any(|l| l.id == lesson_id && l.video.selected),
        "Media is no longer selected"
    );
    let latest = store.get_task(&task.course_id, &task.key)?;
    ensure!(
        latest.approval_id == task.approval_id
            && latest.attempt == task.attempt
            && latest.status == super::store::TaskStatus::Running,
        "Media attempt changed"
    );
    Ok(())
}

#[cfg(unix)]
pub(crate) fn workspace(root: &std::path::Path, name: &str) -> Result<std::fs::File> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    // The runtime parent is trusted configuration; resolve its OS aliases once,
    // then reject writable/foreign/ACL-granted ancestors before creating work.
    let parent = root
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Media parent required"))?
        .canonicalize()?;
    open_trusted(&parent, true)?;
    let root = parent.join(
        root.file_name()
            .ok_or_else(|| anyhow::anyhow!("Media directory required"))?,
    );
    ensure!(
        name.len() == 64 && name.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid media workspace key"
    );
    for path in [root.to_path_buf(), root.join(name)] {
        match std::fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
        let file = open_trusted(&path, true)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_dir() && meta.mode() & 0o077 == 0 && meta.uid() == unsafe { libc::geteuid() },
            "Private owned media directory required"
        );
    }
    open_trusted(&root.join(name), true)
}
#[cfg(unix)]
pub(crate) fn output_file(directory: &std::fs::File, name: &str) -> Result<std::fs::File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    ensure!(
        ["video.mp4", "captions.vtt", "transcript.txt"].contains(&name),
        "Invalid media role"
    );
    let name = std::ffi::CString::new(name)?;
    // SAFETY: directory and fixed single-component filename outlive openat.
    let fd = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    ensure!(fd >= 0, "Cannot open media output");
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    ensure!(file.metadata()?.is_file(), "Media output must be regular");
    Ok(file)
}

pub fn validate_selection(intake: &Intake, syllabus: &Syllabus) -> Result<()> {
    for lesson in &syllabus.lessons {
        ensure!(
            !lesson.video.selected
                || (intake.generate_videos
                    && lesson
                        .video
                        .rationale
                        .as_ref()
                        .is_some_and(|s| !s.trim().is_empty())
                    && lesson
                        .video
                        .estimated_seconds
                        .is_some_and(|n| n > 0 && n <= 600)),
            "Selected video needs opt-in, rationale and bounded duration"
        );
    }
    Ok(())
}
pub fn required_roles(selected: bool) -> Vec<&'static str> {
    if selected {
        vec!["video", "captions", "transcript"]
    } else {
        vec![]
    }
}
/// Read only a hash/size-verified ArtifactStore object; this grants no path or IPC authority.
pub fn read_asset(
    assets: &ArtifactStore,
    reference: &super::engine::ArtifactRef,
) -> Result<Vec<u8>> {
    reference.validate()?;
    let artifact = reference.artifact();
    assets.verify(&artifact)?;
    let mut bytes = Vec::new();
    assets
        .open(&artifact)?
        .take(reference.bytes + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 == reference.bytes,
        "Artifact size changed"
    );
    // Rehash the actual bytes returned; verification and open are separate operations.
    use sha2::{Digest, Sha256};
    ensure!(
        hex::encode(Sha256::digest(&bytes)) == reference.sha256,
        "Artifact hash changed"
    );
    Ok(bytes)
}
fn u32be(bytes: &[u8]) -> Result<u32> {
    Ok(u32::from_be_bytes(
        bytes
            .get(..4)
            .ok_or_else(|| anyhow::anyhow!("Truncated MP4"))?
            .try_into()?,
    ))
}
fn boxes(mut bytes: &[u8]) -> Result<Vec<([u8; 4], &[u8])>> {
    let mut result = Vec::new();
    while !bytes.is_empty() {
        ensure!(
            result.len() < 4096 && bytes.len() >= 8,
            "Invalid MP4 box count/header"
        );
        let mut size = u32be(bytes)? as usize;
        let mut header = 8;
        if size == 1 {
            size = usize::try_from(u64::from_be_bytes(
                bytes
                    .get(8..16)
                    .ok_or_else(|| anyhow::anyhow!("Truncated MP4"))?
                    .try_into()?,
            ))?;
            header = 16;
        } else if size == 0 {
            size = bytes.len();
        }
        ensure!(
            size >= header && size <= bytes.len(),
            "Invalid MP4 box size"
        );
        result.push((bytes[4..8].try_into()?, &bytes[header..size]));
        bytes = &bytes[size..];
    }
    Ok(result)
}
fn one<'a>(items: &[([u8; 4], &'a [u8])], kind: &[u8; 4]) -> Result<&'a [u8]> {
    let values: Vec<_> = items.iter().filter(|(k, _)| k == kind).collect();
    ensure!(values.len() == 1, "Missing/duplicate required MP4 box");
    Ok(values[0].1)
}
/// Restrictive envelope checks for OUR H264/AAC output, not a general media decoder.
/// Full decode is performed by the trusted renderer before publication.
pub fn validate_mp4(bytes: &[u8], duration_ms: u64, width: u32, height: u32) -> Result<()> {
    ensure!(
        duration_ms > 0 && duration_ms <= 600000 && width == 1280 && height == 720,
        "Invalid media dimensions/duration"
    );
    let root = boxes(bytes)?;
    let brand = one(&root, b"ftyp")?;
    ensure!(
        brand.len() >= 8
            && [b"isom", b"mp42", b"mp41"]
                .iter()
                .any(|b| brand.starts_with(*b)),
        "Unsupported MP4 brand"
    );
    ensure!(!one(&root, b"mdat")?.is_empty(), "Empty MP4 data");
    let movie = boxes(one(&root, b"moov")?)?;
    let mvhd = one(&movie, b"mvhd")?;
    ensure!(mvhd.first() == Some(&0), "Unsupported MP4 movie header");
    let scale = u32be(mvhd.get(12..).unwrap_or_default())? as u64;
    let ticks = u32be(mvhd.get(16..).unwrap_or_default())? as u64;
    ensure!(scale > 0, "Invalid MP4 timescale");
    let actual = ticks * 1000 / scale;
    ensure!(
        actual.abs_diff(duration_ms) <= 250,
        "MP4 duration differs from narration"
    );
    let mut kinds = Vec::new();
    for (_, track) in movie.iter().filter(|(kind, _)| kind == b"trak") {
        let track = boxes(track)?;
        ensure!(
            !track.iter().any(|(k, _)| k == b"tref"),
            "External MP4 tracks prohibited"
        );
        let mdia = boxes(one(&track, b"mdia")?)?;
        let handler = one(&mdia, b"hdlr")?;
        let kind = handler
            .get(8..12)
            .ok_or_else(|| anyhow::anyhow!("Invalid MP4 handler"))?;
        let minf = boxes(one(&mdia, b"minf")?)?;
        let dinf = boxes(one(&minf, b"dinf")?)?;
        let dref = one(&dinf, b"dref")?;
        ensure!(
            u32be(dref.get(4..).unwrap_or_default())? == 1,
            "Invalid MP4 data references"
        );
        let refs = boxes(dref.get(8..).unwrap_or_default())?;
        ensure!(
            refs.len() == 1 && refs[0].0 == *b"url " && refs[0].1 == [0, 0, 0, 1],
            "External MP4 reference prohibited"
        );
        let stbl = boxes(one(&minf, b"stbl")?)?;
        let stsd = one(&stbl, b"stsd")?;
        ensure!(
            u32be(stsd.get(4..).unwrap_or_default())? == 1,
            "Invalid MP4 sample descriptions"
        );
        let entries = boxes(stsd.get(8..).unwrap_or_default())?;
        ensure!(entries.len() == 1, "Invalid MP4 sample entry");
        if kind == b"vide" {
            ensure!(entries[0].0 == *b"avc1", "Video must be H264");
            let data = entries[0].1;
            ensure!(
                data.get(24..28) == Some(&[5, 0, 2, 208]),
                "MP4 dimensions differ from output"
            );
        } else {
            ensure!(
                kind == b"soun" && entries[0].0 == *b"mp4a",
                "Audio must be AAC"
            );
        }
        kinds.push(kind);
    }
    kinds.sort();
    ensure!(
        kinds == [b"soun".as_slice(), b"vide".as_slice()],
        "Exactly one audio and video track required"
    );
    Ok(())
}
fn timestamp(value: &str) -> Result<u64> {
    let bytes = value.as_bytes();
    ensure!(
        bytes.len() == 12
            && bytes[2] == b':'
            && bytes[5] == b':'
            && bytes[8] == b'.'
            && bytes
                .iter()
                .enumerate()
                .all(|(i, c)| matches!(i, 2 | 5 | 8) || c.is_ascii_digit()),
        "Invalid caption timestamp"
    );
    let h: u64 = value[0..2].parse()?;
    let m: u64 = value[3..5].parse()?;
    let s: u64 = value[6..8].parse()?;
    let ms: u64 = value[9..12].parse()?;
    ensure!(m < 60 && s < 60, "Invalid caption timestamp range");
    Ok(((h * 60 + m) * 60 + s) * 1000 + ms)
}
fn validate_captions(text: &str, duration: u64) -> Result<()> {
    ensure!(
        text.len() <= 128 * 1024
            && text.starts_with("WEBVTT\n\n")
            && !text.contains('<')
            && !text.contains('\r'),
        "Invalid media captions"
    );
    let mut end = 0;
    let mut count = 0;
    for block in text[8..].trim_end().split("\n\n") {
        count += 1;
        ensure!(count <= 24, "Too many caption scenes");
        let mut lines = block.lines();
        ensure!(
            lines.next() == Some(count.to_string().as_str()),
            "Invalid caption cue order"
        );
        let (a, b) = lines
            .next()
            .and_then(|s| s.split_once(" --> "))
            .ok_or_else(|| anyhow::anyhow!("Caption timing required"))?;
        let start = timestamp(a)?;
        let next = timestamp(b)?;
        ensure!(
            start == end && next > start && next <= duration,
            "Caption timing differs from narration"
        );
        ensure!(lines.any(|s| !s.trim().is_empty()), "Empty caption cue");
        end = next;
    }
    ensure!(
        count > 0 && end == duration,
        "Captions must cover narration duration"
    );
    Ok(())
}
pub fn validate_output(assets: &ArtifactStore, output: &MediaOutput) -> Result<()> {
    ensure!(
        output.schema_version == 1
            && !output.lesson_id.is_empty()
            && output.voice == "Samantha"
            && output.renderer_version == "macos-say-fixed-slides-v1",
        "Unsupported media provenance"
    );
    ensure!(
        output.captions.bytes <= 128 * 1024 && output.transcript.bytes <= 128 * 1024,
        "Media text exceeds limits"
    );
    validate_mp4(
        &read_asset(assets, &output.video)?,
        output.duration_ms,
        output.width,
        output.height,
    )?;
    let captions = read_asset(assets, &output.captions)?;
    let captions = std::str::from_utf8(&captions)?;
    validate_captions(captions, output.duration_ms)?;
    let transcript = read_asset(assets, &output.transcript)?;
    ensure!(
        transcript.len() <= 128 * 1024 && !std::str::from_utf8(&transcript)?.trim().is_empty(),
        "Invalid media transcript"
    );
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
#[path = "media_stock_policy_tests.rs"]
mod media_stock_policy_tests;
