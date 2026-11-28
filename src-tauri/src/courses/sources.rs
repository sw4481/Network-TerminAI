//! Bounded snapshot -> isolated extractor -> immutable evidence attachment.
use super::{
    fetch::SourceFetcher,
    runtime::CourseRuntime,
    store::{
        Locator, SectionStatus, SourceDraft, SourceKind, SourceOrigin, SourceRecord, SourceSection,
        SourceWarning,
    },
    worker::{ExtractionReport, ExtractionRequest, ProbeCancellation, WorkerSupervisor},
};
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::Arc,
    time::Duration,
};
use tempfile::{NamedTempFile, TempDir};
const MAX_BYTES: u64 = 256 * 1024 * 1024;
struct Stop(ProbeCancellation);
impl Drop for Stop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
struct Snapshot {
    _dir: TempDir,
    input: NamedTempFile,
    output: NamedTempFile,
    hash: String,
    bytes: u64,
}
fn label(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
}
fn kind_name(kind: &SourceKind) -> &'static str {
    match kind {
        SourceKind::Pdf => "pdf",
        SourceKind::Txt => "txt",
        SourceKind::Md => "md",
        SourceKind::Html => "html",
        SourceKind::Docx => "docx",
        SourceKind::Pptx => "pptx",
        SourceKind::Xlsx => "xlsx",
        SourceKind::Audio => "audio",
        SourceKind::Video => "video",
    }
}
fn snapshot(mut source: File, stop: ProbeCancellation) -> Result<Snapshot> {
    let before = source.metadata()?;
    ensure!(
        before.is_file() && before.len() > 0 && before.len() <= MAX_BYTES,
        "source must be a nonempty regular file at most 256 MiB"
    );
    source.seek(SeekFrom::Start(0))?;
    let dir = tempfile::tempdir()?;
    let mut input = NamedTempFile::new_in(dir.path())?;
    let output = NamedTempFile::new_in(dir.path())?;
    let mut hash = Sha256::new();
    let mut bytes = 0u64;
    let mut buffer = [0u8; 65536];
    loop {
        ensure!(!stop.is_cancelled(), "source import cancelled");
        let capacity = buffer.len().min((before.len() - bytes + 1) as usize);
        let n = source.read(&mut buffer[..capacity])?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        ensure!(bytes <= before.len(), "source changed while snapshotting");
        input.write_all(&buffer[..n])?;
        hash.update(&buffer[..n]);
    }
    let after = source.metadata()?;
    ensure!(
        bytes == before.len()
            && after.len() == before.len()
            && after.modified().ok() == before.modified().ok(),
        "source changed while snapshotting"
    );
    input.flush()?;
    input.as_file().sync_all()?;
    Ok(Snapshot {
        _dir: dir,
        input,
        output,
        hash: format!("{:x}", hash.finalize()),
        bytes,
    })
}
fn sections(
    mut file: File,
    kind: &SourceKind,
    report: &ExtractionReport,
) -> Result<Vec<SourceSection>> {
    ensure!(
        file.metadata()?.len() <= 32 * 1024 * 1024,
        "extraction output exceeds limit"
    );
    file.seek(SeekFrom::Start(0))?;
    let mut reader = BufReader::new(file);
    let mut rows = Vec::new();
    let mut total = 0u64;
    let mut output_bytes = 0usize;
    let mut empty = 0u32;
    let mut seen = std::collections::BTreeSet::new();
    let mut previous_start = 0;
    if matches!(kind, SourceKind::Audio | SourceKind::Video) {
        ensure!(
            (1..=600_000).contains(&report.units)
                && report.no_text == 0
                && report.warnings == [SourceWarning::MachineTranscript],
            "invalid audio duration or machine transcript warning"
        );
    }
    loop {
        let mut line = Vec::new();
        (&mut reader)
            .take(256 * 1024 + 1)
            .read_until(b'\n', &mut line)?;
        if line.is_empty() {
            break;
        }
        output_bytes += line.len();
        ensure!(
            output_bytes <= 32 * 1024 * 1024
                && line.len() <= 256 * 1024
                && line.last() == Some(&b'\n')
                && rows.len() < 10000,
            "invalid extraction frame limits"
        );
        let row: SourceSection = serde_json::from_slice(&line)
            .map_err(|_| anyhow::anyhow!("invalid extraction section schema"))?;
        ensure!(
            row.ordinal as usize == rows.len() && row.text.len() <= 32 * 1024,
            "invalid extraction section order or text size"
        );
        total += row.text.len() as u64;
        ensure!(total <= 16 * 1024 * 1024, "extracted text exceeds limit");
        let (start, end) = match (&row.locator, kind) {
            (Locator::Pdf { page }, SourceKind::Pdf) => {
                seen.insert(*page);
                (*page, *page)
            }
            (Locator::PdfPages { pages }, SourceKind::Pdf) => {
                ensure!(
                    (2..=2000).contains(&pages.len())
                        && pages.windows(2).all(|p| p[0] < p[1])
                        && pages[0] > 0
                        && pages[pages.len() - 1] <= report.units,
                    "invalid physical PDF pages"
                );
                seen.extend(pages.iter().copied());
                (pages[0], pages[pages.len() - 1])
            }
            (Locator::Document { block, .. }, SourceKind::Docx) => {
                seen.insert(*block);
                (*block, *block)
            }
            (Locator::Slide { slide }, SourceKind::Pptx) => {
                seen.insert(*slide);
                (*slide, *slide)
            }
            (Locator::Sheet { index, .. }, SourceKind::Xlsx) => {
                seen.insert(*index);
                (*index, *index)
            }
            (Locator::Lines { start, end }, SourceKind::Txt | SourceKind::Md) => (*start, *end),
            (Locator::Html { block, .. }, SourceKind::Html) => (*block, *block),
            (Locator::Time { start_ms, end_ms }, SourceKind::Audio | SourceKind::Video) => {
                ensure!(
                    end_ms > start_ms && *end_ms <= u64::from(report.units),
                    "audio timestamp outside reported duration"
                );
                ((*start_ms).try_into()?, (*end_ms).try_into()?)
            }
            _ => bail!("extraction locator kind mismatch"),
        };
        if matches!(kind, SourceKind::Audio | SourceKind::Video) {
            ensure!(
                start >= previous_start,
                "audio timestamps must be nondecreasing"
            );
            previous_start = start;
        } else {
            ensure!(
                start > 0 && end >= start && end <= report.units,
                "extraction locator outside reported units"
            );
        }
        match row.status {
            SectionStatus::NoText => {
                ensure!(row.text.is_empty(), "invalid empty section");
                empty += 1;
            }
            SectionStatus::Ready => ensure!(!row.text.is_empty(), "invalid ready section"),
        }
        rows.push(row);
    }
    ensure!(
        rows.len() == report.sections as usize
            && total == report.text_bytes
            && empty == report.no_text,
        "extraction report count mismatch"
    );
    if matches!(
        kind,
        SourceKind::Pdf | SourceKind::Docx | SourceKind::Pptx | SourceKind::Xlsx
    ) {
        ensure!(
            report.units > 0 && seen.len() == report.units as usize,
            "extraction must represent every physical source unit"
        );
    }
    ensure!(
        rows.iter().any(|row| !row.text.trim().is_empty()),
        "{}",
        if report.extractor_version == "basic-v1" {
            "source contains no extractable text; scanned PDF requires OCR (unsupported)"
        } else {
            "No readable text after advanced extraction; provide a clearer/unlocked source"
        }
    );
    Ok(rows)
}
/// Format validation only; callers must separately authorize/fetch the URL safely.
pub fn detect_source_kind(
    prefix: &[u8],
    content_type: Option<&str>,
    display_url: &str,
) -> Result<SourceKind> {
    let url =
        url::Url::parse(display_url).map_err(|_| anyhow::anyhow!("invalid fetched display URL"))?;
    ensure!(
        matches!(url.scheme(), "http" | "https") && url.host_str().is_some(),
        "unsupported source URL"
    );
    let extension = Path::new(url.path())
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime = content_type
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap()
        .trim()
        .to_ascii_lowercase();
    if prefix.starts_with(b"%PDF-") {
        return Ok(SourceKind::Pdf);
    }
    let wav = prefix.len() >= 12 && &prefix[..4] == b"RIFF" && &prefix[8..12] == b"WAVE";
    let mp3 = prefix.starts_with(b"ID3")
        || (prefix.len() >= 4
            && prefix[0] == 255
            && prefix[1] & 0xe0 == 0xe0
            && prefix[1] & 6 == 2
            && prefix[1] & 0x18 != 8
            && !matches!(prefix[2] >> 4, 0 | 15)
            && prefix[2] & 12 != 12);
    let mp4 = prefix.len() >= 12
        && &prefix[4..8] == b"ftyp"
        && matches!(
            &prefix[8..12],
            b"isom" | b"iso2" | b"mp41" | b"mp42" | b"avc1" | b"M4V "
        );
    match (mime.as_str(), extension.as_str()) {
        ("audio/mpeg" | "audio/mp3", _) if mp3 => Ok(SourceKind::Audio),
        ("audio/wav" | "audio/x-wav" | "audio/wave", _) if wav => Ok(SourceKind::Audio),
        ("video/mp4", _) if mp4 => Ok(SourceKind::Video),
        ("text/html" | "application/xhtml+xml", _) => Ok(SourceKind::Html),
        ("text/markdown", _) | ("text/plain", "md") => Ok(SourceKind::Md),
        ("text/plain", _) => Ok(SourceKind::Txt),
        ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", _)
            if prefix.starts_with(b"PK\x03\x04") =>
        {
            Ok(SourceKind::Docx)
        }
        ("application/vnd.openxmlformats-officedocument.presentationml.presentation", _)
            if prefix.starts_with(b"PK\x03\x04") =>
        {
            Ok(SourceKind::Pptx)
        }
        ("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", _)
            if prefix.starts_with(b"PK\x03\x04") =>
        {
            Ok(SourceKind::Xlsx)
        }
        _ => bail!("unsupported source format or content type"),
    }
}
pub struct CourseSources {
    runtime: Arc<CourseRuntime>,
    worker: WorkerSupervisor,
    source_decoder: Option<WorkerSupervisor>,
    source_audio: Option<WorkerSupervisor>,
    docling: bool,
    model_dir: Option<std::path::PathBuf>,
}
impl CourseSources {
    pub fn new(runtime: Arc<CourseRuntime>, worker: WorkerSupervisor) -> Self {
        Self {
            runtime,
            worker,
            source_decoder: None,
            source_audio: None,
            docling: false,
            model_dir: None,
        }
    }
    /// Optional native converter. model_dir is trusted application configuration, never source data.
    pub fn with_docling(
        runtime: Arc<CourseRuntime>,
        worker: WorkerSupervisor,
        model_dir: Option<std::path::PathBuf>,
    ) -> Self {
        Self {
            runtime,
            worker,
            source_decoder: None,
            source_audio: None,
            docling: true,
            model_dir,
        }
    }
    /// Pair the native ASR supervisor with a separately configured isolated decoder.
    /// Configuration comes from the application, never from a source or IPC payload.
    pub fn with_source_decoder(mut self, decoder: WorkerSupervisor) -> Self {
        self.source_decoder = Some(decoder);
        self
    }
    /// Optional native ASR for mixed document/direct-media URL importers.
    pub fn with_source_audio(mut self, audio: WorkerSupervisor) -> Self {
        self.source_audio = Some(audio);
        self
    }
    fn advanced_kind(&self, kind: &SourceKind) -> Result<bool> {
        match kind {
            SourceKind::Video => {
                ensure!(
                    self.source_decoder.is_some(),
                    "Trusted source decoder configuration is unavailable"
                );
                Ok(false)
            }
            SourceKind::Docx | SourceKind::Pptx | SourceKind::Xlsx => {
                ensure!(
                    self.docling,
                    "Office import requires optional advanced Docling extraction"
                );
                Ok(true)
            }
            SourceKind::Pdf => Ok(self.docling),
            _ => Ok(false),
        }
    }
    fn revision(&self, id: &str, title: &str) -> Result<i64> {
        ensure!(
            cfg!(unix),
            "source import requires Unix anchored storage and process ownership"
        );
        ensure!(
            (1..=128).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                && label(title),
            "invalid course identity or source title"
        );
        Ok(self.runtime.store.get(id)?.revision)
    }
    pub async fn import_file(
        &self,
        id: &str,
        title: &str,
        kind: SourceKind,
        path: &Path,
        deadline: Duration,
        cancel: ProbeCancellation,
    ) -> Result<SourceRecord> {
        let _slot = self
            .runtime
            .active_job
            .try_lock()
            .map_err(|_| anyhow::anyhow!("a course job is already active"))?;
        let revision = self.revision(id, title)?;
        let end = tokio::time::Instant::now()
            .checked_add(deadline)
            .context("invalid source import deadline")?;
        self.advanced_kind(&kind)?;
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .context("source requires a valid basename")?
            .to_owned();
        ensure!(
            label(&name) && !name.contains(['/', '\\']) && name != "." && name != "..",
            "invalid source basename"
        );
        let stop = Stop(ProbeCancellation::new());
        let copy_stop = stop.0.clone();
        let path = path.to_owned();
        let work = async {
            let snapshot = tokio::task::spawn_blocking(move || {
                let mut options = OpenOptions::new();
                options.read(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
                }
                let file = options.open(path).context("cannot open selected source")?;
                snapshot(file, copy_stop)
            })
            .await
            .context("source snapshot task failed")??;
            self.attach(
                id,
                title,
                kind,
                SourceOrigin::Local { display_name: name },
                revision,
                snapshot,
                end,
                cancel.clone(),
            )
            .await
        };
        tokio::select! {biased;_=cancel.cancelled()=>bail!("source import cancelled"),result=tokio::time::timeout_at(end,work)=>result.context("source import deadline exceeded")?}
    }
    pub async fn import_url(
        &self,
        id: &str,
        title: &str,
        url: &str,
        deadline: Duration,
        cancel: ProbeCancellation,
    ) -> Result<SourceRecord> {
        let _slot = self
            .runtime
            .active_job
            .try_lock()
            .map_err(|_| anyhow::anyhow!("a course job is already active"))?;
        let revision = self.revision(id, title)?;
        let end = tokio::time::Instant::now()
            .checked_add(deadline)
            .context("invalid source import deadline")?;
        let stop = Stop(ProbeCancellation::new());
        let copy_stop = stop.0.clone();
        let work = async {
            let mut fetched = SourceFetcher::default()
                .fetch(url)
                .await
                .context("source fetch failed")?;
            let mut magic = [0; 32];
            let read = fetched.file.read(&mut magic)?;
            fetched.file.seek(SeekFrom::Start(0))?;
            let kind = detect_source_kind(
                &magic[..read],
                fetched.content_type.as_deref(),
                &fetched.display_url,
            )?;
            self.advanced_kind(&kind)?;
            let expected = (fetched.sha256, fetched.bytes);
            let origin = SourceOrigin::Web {
                display_url: fetched.display_url,
                origin_hash: fetched.origin_hash,
                query_omitted: fetched.query_omitted,
                fetched_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            };
            let snapshot = tokio::task::spawn_blocking(move || snapshot(fetched.file, copy_stop))
                .await
                .context("source snapshot task failed")??;
            ensure!(
                (snapshot.hash.clone(), snapshot.bytes) == expected,
                "fetched snapshot identity mismatch"
            );
            self.attach(
                id,
                title,
                kind,
                origin,
                revision,
                snapshot,
                end,
                cancel.clone(),
            )
            .await
        };
        tokio::select! {biased;_=cancel.cancelled()=>bail!("source import cancelled"),result=tokio::time::timeout_at(end,work)=>result.context("source import deadline exceeded")?}
    }
    pub(crate) fn worker(&self) -> &WorkerSupervisor {
        &self.worker
    }
    /// Caller holds this runtime's active_job slot; prepare only, never attach to SQLite.
    pub(crate) async fn prepare_crawl_page(
        &self,
        id: &str,
        fetched: super::fetch::FetchedSource,
        fetched_at: String,
        end: tokio::time::Instant,
        cancel: ProbeCancellation,
    ) -> Result<(SourceDraft, Vec<SourceSection>)> {
        ensure!(fetched.bytes <= 8 * 1024 * 1024, "crawl page exceeds limit");
        let mime = fetched
            .content_type
            .as_deref()
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap()
            .trim()
            .to_ascii_lowercase();
        ensure!(
            matches!(mime.as_str(), "text/html" | "application/xhtml+xml"),
            "crawl pages must be HTML"
        );
        let expected = (fetched.sha256.clone(), fetched.bytes);
        let origin = SourceOrigin::Web {
            display_url: fetched.display_url,
            origin_hash: fetched.origin_hash,
            query_omitted: fetched.query_omitted,
            fetched_at,
        };
        let stop = Stop(ProbeCancellation::new());
        let flag = stop.0.clone();
        let snapshot = tokio::task::spawn_blocking(move || snapshot(fetched.file, flag))
            .await
            .context("crawl snapshot task failed")??;
        ensure!(
            (snapshot.hash.clone(), snapshot.bytes) == expected,
            "crawl snapshot identity mismatch"
        );
        self.prepare(
            id,
            "Website page",
            SourceKind::Html,
            origin,
            snapshot,
            end,
            cancel,
        )
        .await
    }
    async fn attach(
        &self,
        id: &str,
        title: &str,
        kind: SourceKind,
        origin: SourceOrigin,
        revision: i64,
        snapshot: Snapshot,
        end: tokio::time::Instant,
        cancel: ProbeCancellation,
    ) -> Result<SourceRecord> {
        ensure!(
            self.runtime.store.get(id)?.revision == revision,
            "course revision changed during source import"
        );
        let (draft, sections) = self
            .prepare(id, title, kind, origin, snapshot, end, cancel)
            .await?;
        self.runtime
            .store
            .attach_source(id, revision, draft, sections)
    }
    async fn prepare(
        &self,
        id: &str,
        title: &str,
        kind: SourceKind,
        origin: SourceOrigin,
        snapshot: Snapshot,
        end: tokio::time::Instant,
        cancel: ProbeCancellation,
    ) -> Result<(SourceDraft, Vec<SourceSection>)> {
        let revision = self.runtime.store.get(id)?.revision;
        let mut decoded = None;
        if matches!(kind, SourceKind::Audio | SourceKind::Video) {
            let mut header = [0; 12];
            let mut input = snapshot.input.as_file().try_clone()?;
            input.seek(SeekFrom::Start(0))?;
            let count = input.read(&mut header)?;
            let wav = count == 12 && &header[..4] == b"RIFF" && &header[8..] == b"WAVE";
            if kind == SourceKind::Video || !wav {
                let decoder = self
                    .source_decoder
                    .as_ref()
                    .context("Trusted source decoder configuration is unavailable")?;
                let wav = NamedTempFile::new_in(snapshot._dir.path())?;
                let report = decoder
                    .decode_source(
                        id,
                        ExtractionRequest {
                            input_path: snapshot.input.path().to_owned(),
                            output_path: wav.path().to_owned(),
                            kind: kind_name(&kind).into(),
                            sha256: snapshot.hash.clone(),
                        },
                        end.saturating_duration_since(tokio::time::Instant::now()),
                        cancel.clone(),
                    )
                    .await
                    .map_err(|e| anyhow::anyhow!("{} ({})", e.message, e.code))?;
                ensure!(
                    wav.as_file().metadata()?.len() == report.bytes,
                    "decoded WAV size mismatch"
                );
                decoded = Some((wav, report));
            }
        }
        let request = ExtractionRequest {
            input_path: decoded
                .as_ref()
                .map(|(wav, _)| wav.path())
                .unwrap_or(snapshot.input.path())
                .to_owned(),
            output_path: snapshot.output.path().to_owned(),
            kind: if matches!(kind, SourceKind::Audio | SourceKind::Video) {
                "audio"
            } else {
                kind_name(&kind)
            }
            .into(),
            sha256: decoded
                .as_ref()
                .map(|(_, report)| report.sha256.clone())
                .unwrap_or_else(|| snapshot.hash.clone()),
        };
        ensure!(
            self.runtime.store.get(id)?.revision == revision,
            "course revision changed before source transcription"
        );
        let remaining = end.saturating_duration_since(tokio::time::Instant::now());
        let result = if self.advanced_kind(&kind)? {
            self.worker
                .extract_docling(
                    id,
                    "source_extract",
                    1,
                    request,
                    self.model_dir.clone(),
                    remaining,
                    cancel.clone(),
                )
                .await
        } else {
            let worker = if matches!(kind, SourceKind::Audio | SourceKind::Video) {
                self.source_audio.as_ref().unwrap_or(&self.worker)
            } else {
                &self.worker
            };
            worker
                .extract(id, "source_extract", 1, request, remaining, cancel.clone())
                .await
        };
        let report = result.map_err(|e| anyhow::anyhow!("{} ({})", e.message, e.code))?;
        let extractor_version = if let Some((_, decoded)) = &decoded {
            let binding = format!(
                "{}:{}:{}",
                decoded.extractor_version, decoded.sha256, report.extractor_version
            );
            format!(
                "{}:{:x}",
                if kind == SourceKind::Video {
                    "video-transcript-only-v1"
                } else {
                    "source-audio-v1"
                },
                Sha256::digest(binding.as_bytes())
            )
        } else {
            report.extractor_version.clone()
        };
        let warnings = report.warnings.clone();
        let output = snapshot.output.as_file().try_clone()?;
        let parsed_kind = kind.clone();
        let rows = tokio::task::spawn_blocking(move || sections(output, &parsed_kind, &report))
            .await
            .context("extraction validation task failed")??;
        ensure!(
            !cancel.is_cancelled() && tokio::time::Instant::now() < end,
            "source import cancelled or deadline exceeded"
        );
        ensure!(
            self.runtime.store.get(id)?.revision == revision,
            "course revision changed during source transcription"
        );
        if let Some((wav, report)) = decoded {
            let file = wav.as_file().try_clone()?;
            let runtime = self.runtime.clone();
            tokio::task::spawn_blocking(move || {
                runtime.assets.publish(file, report.bytes, &report.sha256)
            })
            .await
            .context("decoded WAV publication task failed")??;
        }
        let file = snapshot.input.as_file().try_clone()?;
        let runtime = self.runtime.clone();
        let hash = snapshot.hash.clone();
        let bytes = snapshot.bytes;
        // A dropped publication may leave a verified unreferenced blob, never an attached source.
        tokio::task::spawn_blocking(move || runtime.assets.publish(file, bytes, &hash))
            .await
            .context("source publication task failed")?
            .context("cannot publish verified source snapshot")?;
        ensure!(
            !cancel.is_cancelled() && tokio::time::Instant::now() < end,
            "source import cancelled or deadline exceeded"
        );
        Ok((
            SourceDraft {
                title: title.into(),
                kind,
                origin,
                sha256: snapshot.hash,
                bytes: snapshot.bytes,
                extractor_version,
                warnings,
            },
            rows,
        ))
    }
}
