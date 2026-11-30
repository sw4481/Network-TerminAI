//! Reachable native workspace operations. No configured remote call without a stored grant.
use super::*;
use crate::courses::{
    crawl::SourceCrawl,
    service::{CourseDetail, ImportResult, Job, JobAction, JobResult, JobState},
    sources::CourseSources,
    store::{AnalysisAuthorization, CrawlPage, CrawlPlan, SourceKind},
    worker::WorkerSupervisor,
};
use anyhow::{ensure, Result as AnyResult};
use std::{path::PathBuf, sync::Arc, time::Duration};
const STAGE_ERROR:&str="Course request rejected. Refresh the revision; verify ownership, local backend availability, current approval/provider, budget and outstanding liability.";
#[derive(Serialize)]
pub struct Capability {
    available: bool,
    reason: Option<String>,
}
#[derive(Serialize)]
pub struct Capabilities {
    documents: Capability,
    advanced_documents: Capability,
    audio_wav: Capability,
    media_sources: Capability,
    analysis: Capability,
    generation: Capability,
    video: Capability,
    export: Capability,
    platform: String,
}
fn capability(available: bool, reason: &str) -> Capability {
    Capability {
        available,
        reason: (!available).then(|| reason.into()),
    }
}
fn worker() -> AnyResult<WorkerSupervisor> {
    let w = WorkerSupervisor::production()
        .map_err(|_| anyhow::anyhow!("isolated Python unavailable"))?;
    ensure!(w.available(), "isolated Python unavailable");
    Ok(w)
}
fn audio_model() -> Option<PathBuf> {
    std::env::var_os("CCIE_COURSE_WHISPER_MODEL")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SourceDecoderConfig {
    ffmpeg: crate::courses::media::TrustedTool,
}
fn source_decoder() -> AnyResult<WorkerSupervisor> {
    // Explicit operator environment only; never a source/model/IPC executable path.
    let raw = match std::env::var("CCIE_COURSE_SOURCE_DECODER_CONFIG") {
        Ok(raw) => raw,
        Err(std::env::VarError::NotPresent) => {
            let media = crate::courses::media::ToolConfig::configured()?;
            serde_json::to_string(
                &serde_json::json!({"ffmpeg":media.tools.get("ffmpeg").ok_or_else(||anyhow::anyhow!("encoder unavailable"))?}),
            )?
        }
        Err(_) => anyhow::bail!("invalid source decoder configuration"),
    };
    ensure!(
        raw.len() <= 8192,
        "source decoder configuration exceeds limit"
    );
    let config: SourceDecoderConfig = serde_json::from_str(&raw)?;
    ensure!(
        config.ffmpeg.path.is_absolute()
            && config.ffmpeg.path.is_file()
            && config.ffmpeg.sha256.len() == 64
            && config
                .ffmpeg
                .sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "invalid trusted source decoder"
    );
    worker()?
        .with_source_decoder(serde_json::to_string(&config)?)
        .map_err(|_| anyhow::anyhow!("source decoder unavailable"))
}
fn source_audio() -> AnyResult<WorkerSupervisor> {
    WorkerSupervisor::native_audio(
        std::env::current_exe()?,
        audio_model()
            .ok_or_else(|| anyhow::anyhow!("verified audio model configuration required"))?,
    )
    .map_err(|_| anyhow::anyhow!("audio unavailable"))
}
async fn url_importer(rt: Arc<CourseRuntime>) -> AnyResult<CourseSources> {
    let python = worker()?;
    let models = docling_models();
    let advanced = models.is_some()
        && python
            .local_capabilities()
            .await
            .map(|c| c.advanced_documents)
            .unwrap_or(false);
    let mut importer = if advanced {
        CourseSources::with_docling(rt, python, models)
    } else {
        CourseSources::new(rt, python)
    };
    // These are optional for documents/WAV; required media fails closed at import.
    if let Ok(audio) = source_audio() {
        importer = importer.with_source_audio(audio);
    }
    if let Ok(decoder) = source_decoder() {
        importer = importer.with_source_decoder(decoder);
    }
    Ok(importer)
}
fn docling_models() -> Option<PathBuf> {
    std::env::var_os("CCIE_COURSE_DOCLING_MODELS")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
}
fn saved_db(db: &parking_lot::Mutex<rusqlite::Connection>) -> AnyResult<ProviderConfig> {
    let saved = super::super::read_ai_config(&db.lock())
        .map_err(|_| anyhow::anyhow!("saved provider unavailable"))?
        .ok_or_else(|| anyhow::anyhow!("configure provider first"))?;
    Ok(ProviderConfig {
        provider: saved.provider,
        model: saved.model,
        api_key: saved.api_key.filter(|v| !v.trim().is_empty()),
        base_url: saved.base_url.filter(|v| !v.trim().is_empty()),
    })
}
pub(super) fn owned_runtime(state: &AppState) -> Result<Arc<CourseRuntime>, String> {
    state
        .courses
        .as_ref()
        .cloned()
        .map_err(|_| "Course runtime unavailable in this instance.".into())
}
fn current(rt: &CourseRuntime, id: &str, revision: i64) -> AnyResult<()> {
    ensure!(rt.store.get(id)?.revision == revision, "stale revision");
    Ok(())
}
#[tauri::command]
pub async fn course_capabilities(state: State<'_, AppState>) -> Result<Capabilities, String> {
    let native = runtime(&state).is_ok() && cfg!(unix);
    let local = if native {
        match worker() {
            Ok(w) => w.local_capabilities().await.ok(),
            Err(_) => None,
        }
    } else {
        None
    };
    let compiler = match WorkerSupervisor::compiler() {
        Ok(worker) => worker
            .compiler_capabilities()
            .await
            .ok()
            .is_some_and(|c| c.available && c.version.as_deref() == Some("1.7.4")),
        Err(_) => false,
    };
    let video = if local.is_some() {
        tauri::async_runtime::spawn_blocking(|| {
            crate::courses::media::ToolConfig::configured().is_ok()
        })
        .await
        .unwrap_or(false)
    } else {
        false
    };
    let media_sources = if native && local.is_some() && audio_model().is_some() {
        tauri::async_runtime::spawn_blocking(|| source_decoder().is_ok())
            .await
            .unwrap_or(false)
    } else {
        false
    };
    Ok(Capabilities{
        documents:capability(local.as_ref().is_some_and(|c|c.basic_documents),"Configure isolated course Python with pinned pypdf 6.12.2; no automatic install."),
        advanced_documents:capability(local.as_ref().is_some_and(|c|c.advanced_documents)&&docling_models().is_some(),"Optional pinned courses dependencies and verified CCIE_COURSE_DOCLING_MODELS root required; no downloads."),
        audio_wav:capability(native&&audio_model().is_some(),"Configure the verified English Whisper model via CCIE_COURSE_WHISPER_MODEL for PCM16 mono 16kHz WAV. Model integrity is rechecked before transcription."),
        media_sources:capability(media_sources,"MP3 and self-contained MP4/AAC audio-track imports require Whisper, isolated Python and CCIE_COURSE_SOURCE_DECODER_CONFIG with a trusted FFmpeg path/SHA256 (or configured video toolchain). Integrity is checked again before decode; no visual interpretation or downloads."),
        analysis:capability(local.is_some(),"Isolated course Python is unavailable. Configure it before analysis."),
        generation:capability(native&&compiler,"Install the pinned optional course-compiler package in a separate environment and configure CCIE_COURSE_COMPILER_PYTHON. No automatic install or legacy generator fallback."),
        video:capability(video,"Configure CCIE_COURSE_MEDIA_CONFIG with verified stock macOS speech tools, a trusted licensed encoder/font and explicit license acknowledgement; see COURSES_DEPENDENCIES.md. No downloads or bundled codecs."),
        export:capability(native,"Unix managed artifact storage is required."),platform:std::env::consts::OS.into()
    })
}
#[tauri::command]
pub async fn course_get(
    state: State<'_, AppState>,
    request: CourseRef,
) -> Result<CourseDetail, String> {
    let rt = owned_runtime(&state)?;
    tauri::async_runtime::spawn_blocking(move || {
        rt.detail(&request.course_id)
            .map_err(|_| STAGE_ERROR.into())
    })
    .await
    .map_err(|_| STAGE_ERROR)?
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SourceInput {
    File {
        path: String,
        title: Option<String>,
        extractor: Extractor,
    },
    Url {
        url: String,
        title: Option<String>,
    },
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Extractor {
    Basic,
    Docling,
    Audio,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourcesRequest {
    course_id: String,
    expected_revision: i64,
    sources: Vec<SourceInput>,
}
fn file_kind(path: &str, extractor: &Extractor) -> AnyResult<SourceKind> {
    ensure!(
        path.len() <= 4096 && std::path::Path::new(path).is_absolute(),
        "bounded absolute selected source path required"
    );
    let extension = std::path::Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match (extension.as_str(), extractor) {
        ("wav" | "mp3", Extractor::Audio) => Ok(SourceKind::Audio),
        ("mp4", Extractor::Audio) => Ok(SourceKind::Video),
        ("docx", Extractor::Docling) => Ok(SourceKind::Docx),
        ("pptx", Extractor::Docling) => Ok(SourceKind::Pptx),
        ("xlsx", Extractor::Docling) => Ok(SourceKind::Xlsx),
        ("pdf", Extractor::Basic | Extractor::Docling) => Ok(SourceKind::Pdf),
        ("txt", Extractor::Basic) => Ok(SourceKind::Txt),
        ("md" | "markdown", Extractor::Basic) => Ok(SourceKind::Md),
        ("html" | "htm", Extractor::Basic) => Ok(SourceKind::Html),
        _ => anyhow::bail!("unsupported format/backend pairing"),
    }
}
#[tauri::command]
pub fn course_add_sources(
    state: State<'_, AppState>,
    request: SourcesRequest,
) -> Result<Job, String> {
    let rt = owned_runtime(&state)?;
    let _guard = rt.workspace_request();
    if request.sources.is_empty() || request.sources.len() > 32 {
        return Err("Select 1..32 supported sources.".into());
    }
    let job = rt
        .store
        .start_job(
            &request.course_id,
            request.expected_revision,
            "import",
            None,
            JobAction::Reselect,
        )
        .map_err(|_| STAGE_ERROR)?;
    let returned = job.clone();
    let work_id = returned.id.clone();
    rt.spawn_workspace_job(job,move|rt,cancel|async move{
        let mut ids=vec![];let mut failed=false;let mut results=vec![];
        let total=request.sources.len();
        for (index,input) in request.sources.into_iter().enumerate() {
            if cancel.is_cancelled(){break}
            // Each import captures/checks its own current revision; earlier successful items
            // are retained. Public errors never echo a source path or URL query.
            let result=async {match input {
                SourceInput::File{path,title,extractor}=>{
                    let kind=file_kind(&path,&extractor)?;
                    let title=title.unwrap_or_else(||std::path::Path::new(&path).file_name().and_then(|s|s.to_str()).unwrap_or("Selected source").into());
                    let importer=match extractor {
                        Extractor::Basic=>CourseSources::new(rt.clone(),worker()?),
                        Extractor::Docling=>CourseSources::with_docling(rt.clone(),worker()?,docling_models()),
                        Extractor::Audio=>{
                            let audio = CourseSources::new(rt.clone(),source_audio()?);
                            if path.to_ascii_lowercase().ends_with(".wav") { audio } else { audio.with_source_decoder(source_decoder()?) }
                        },
                    };
                    importer.import_file(&request.course_id,&title,kind,&PathBuf::from(path),Duration::from_secs(600),cancel.clone()).await
                },
                SourceInput::Url{url,title}=>url_importer(rt.clone()).await?.import_url(&request.course_id,title.as_deref().unwrap_or("Public source"),&url,Duration::from_secs(600),cancel.clone()).await,
            }}.await;
            match result{Ok(source)=>{results.push(ImportResult{index,source_id:Some(source.id.clone()),error:None});ids.push(source.id)},Err(_)=>{failed=true;results.push(ImportResult{index,source_id:None,error:Some("Import failed: check supported extension/signature, selected extractor, local models/packages or public-site access policy.".into())});}}
            rt.store.advance_workspace_job(&request.course_id,&work_id,index+1,total,JobResult{source_ids:Some(ids.clone()),import_results:Some(results.clone()),..Default::default()})?;
        }
        for index in results.len()..total {results.push(ImportResult{index,source_id:None,error:Some("Cancelled before this input was processed; reselect it to import.".into())});}
        // Partial successes must remain visible, including when a later item fails/cancels.
        if failed||cancel.is_cancelled(){
            let state=if cancel.is_cancelled(){JobState::Cancelled}else{JobState::NeedsReview};
            rt.store.finish_job(&request.course_id,&work_id,state,Some("Some imports did not complete. Successful sources are retained; reselect missing inputs and verify format/backend requirements.".into()),Some(JobResult{source_ids:Some(ids),import_results:Some(results),..Default::default()}),None)?;
            return Ok((JobResult::default(),None));
        }
        Ok((JobResult{source_ids:Some(ids),import_results:Some(results),..Default::default()},None))
    });
    Ok(job_response(&rt, &returned.course_id, &returned.id).unwrap_or(returned))
}
fn job_response(rt: &CourseRuntime, id: &str, job: &str) -> Result<Job, String> {
    rt.store.job(id, job).map_err(|_| STAGE_ERROR.into())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobRequest {
    course_id: String,
    job_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResumeRequest {
    course_id: String,
    expected_revision: i64,
    job_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetryRequest {
    course_id: String,
    expected_revision: i64,
    job_id: String,
    task_key: String,
    acknowledge_possible_duplicate_charge: bool,
}
#[tauri::command]
pub fn course_job_get(state: State<'_, AppState>, request: JobRequest) -> Result<Job, String> {
    job_response(runtime(&state)?, &request.course_id, &request.job_id)
}
#[tauri::command]
pub fn course_job_cancel(state: State<'_, AppState>, request: JobRequest) -> Result<Job, String> {
    runtime(&state)?
        .cancel_workspace(&request.course_id, &request.job_id)
        .map_err(|_| "Job unavailable or already stopped; refresh its authoritative state.".into())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeRequest {
    course_id: String,
    expected_revision: i64,
    authorization: AnalysisAuthorization,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerateRequest {
    course_id: String,
    expected_revision: i64,
    approval_id: String,
}
fn launch_inference(
    rt: &Arc<CourseRuntime>,
    db: Arc<parking_lot::Mutex<rusqlite::Connection>>,
    job: Job,
    action: JobAction,
) {
    rt.spawn_workspace_job(job.clone(), move |rt, cancel| async move {
        match action {
            JobAction::Analysis { grant_id } => {
                let worker = worker()?;
                let grant = rt.store.analysis_grant(&grant_id)?;
                CourseEngine::new(&rt)
                    .analyze_all(&job.course_id, &grant, || saved_db(&db), &worker, cancel)
                    .await?;
                Ok((JobResult::default(), None))
            }
            JobAction::Generation { approval_id } => {
                let worker = WorkerSupervisor::compiler().map_err(anyhow::Error::new)?;
                let output = CourseEngine::new(&rt)
                    .generate_compiled(
                        &job.course_id,
                        job.revision,
                        &approval_id,
                        || saved_db(&db),
                        &worker,
                        cancel,
                    )
                    .await?;
                Ok((
                    JobResult {
                        missing_outputs: Some(output.missing_outputs.clone()),
                        ..Default::default()
                    },
                    Some(output),
                ))
            }
            _ => anyhow::bail!("invalid inference action"),
        }
    })
}
#[tauri::command]
pub fn course_analyze_start(
    state: State<'_, AppState>,
    request: AnalyzeRequest,
) -> Result<Job, String> {
    let rt = owned_runtime(&state)?;
    let _guard = rt.workspace_request();
    rt.store.ensure_workspace_idle().map_err(|_| STAGE_ERROR)?;
    worker().map_err(|_| "Configure the isolated local course Python environment first.")?;
    let provider = public_provider(&saved_config(&state)?).map_err(|_| STAGE_ERROR)?;
    let disclosure = rt
        .store
        .analysis_disclosure(&request.course_id, request.expected_revision, provider)
        .map_err(|_| STAGE_ERROR)?;
    let grant = rt
        .store
        .save_analysis_grant(&disclosure, request.authorization)
        .map_err(|_| STAGE_ERROR)?;
    let action = JobAction::Analysis { grant_id: grant.id };
    let job = rt
        .store
        .start_job(
            &request.course_id,
            request.expected_revision,
            "analysis",
            None,
            action.clone(),
        )
        .map_err(|_| STAGE_ERROR)?;
    launch_inference(&rt, state.db.clone(), job.clone(), action);
    Ok(job)
}
#[tauri::command]
pub fn course_generate_start(
    state: State<'_, AppState>,
    request: GenerateRequest,
) -> Result<Job, String> {
    let rt = owned_runtime(&state)?;
    let _guard = rt.workspace_request();
    WorkerSupervisor::compiler().map_err(|_| "Configure the separately installed pinned native compiler via CCIE_COURSE_COMPILER_PYTHON first.")?;
    rt.store.verify_content_approval(&request.course_id, &request.approval_id)
        .map_err(|_| "Native generation requires a new explicit content-bound approval. Existing completed lessons remain readable; create and approve a new revision before new writes.")?;
    let view = CourseEngine::new(&rt)
        .plan_get(&request.course_id)
        .map_err(|_| STAGE_ERROR)?;
    let syllabus = view.syllabus.ok_or("Approve a complete syllabus first.")?;
    if syllabus.lessons.iter().any(|l| l.video.selected) {
        crate::courses::media::ToolConfig::configured().map_err(|_| "Configure verified licensed local media tools before selected-video production. See COURSES_DEPENDENCIES.md.")?;
    }
    let current_provider = saved_config(&state)?;
    if !WorkerSupervisor::compiler_provider_supported(&current_provider.provider) {
        return Err("Native compilation requires an OpenAI-compatible saved provider (vllm, openai or nvidia); no request was submitted.".into());
    }
    if syllabus.provider != public_provider(&current_provider).map_err(|_| STAGE_ERROR)? {
        return Err("Saved provider changed; review and approve the current disclosure.".into());
    }
    let action = JobAction::Generation {
        approval_id: request.approval_id.clone(),
    };
    let job = rt
        .store
        .start_job(
            &request.course_id,
            request.expected_revision,
            "generation",
            Some(request.approval_id),
            action.clone(),
        )
        .map_err(|_| STAGE_ERROR)?;
    launch_inference(&rt, state.db.clone(), job.clone(), action);
    Ok(job)
}
#[tauri::command]
pub fn course_job_resume(
    state: State<'_, AppState>,
    request: ResumeRequest,
) -> Result<Job, String> {
    resume(&state, request, None)
}
#[tauri::command]
pub fn course_task_retry(state: State<'_, AppState>, request: RetryRequest) -> Result<Job, String> {
    if !request.acknowledge_possible_duplicate_charge {
        return Err("Acknowledge possible duplicate charges before retrying; unknown liability still blocks dispatch.".into());
    }
    resume(
        &state,
        ResumeRequest {
            course_id: request.course_id,
            expected_revision: request.expected_revision,
            job_id: request.job_id,
        },
        Some(request.task_key),
    )
}
fn resume(state: &AppState, request: ResumeRequest, retry: Option<String>) -> Result<Job, String> {
    let rt = owned_runtime(state)?;
    let _guard = rt.workspace_request();
    rt.store.ensure_workspace_idle().map_err(|_| STAGE_ERROR)?;
    current(&rt, &request.course_id, request.expected_revision).map_err(|_| STAGE_ERROR)?;
    let old = rt
        .store
        .job(&request.course_id, &request.job_id)
        .map_err(|_| STAGE_ERROR)?;
    if old.state.active()
        || old.state == JobState::Completed
        || old.revision != request.expected_revision
    {
        return Err("Only stopped jobs of the current revision can resume.".into());
    }
    let action = rt
        .store
        .job_action(&request.course_id, &request.job_id)
        .map_err(|_| STAGE_ERROR)?;
    if rt
        .store
        .cost_summary(&request.course_id)
        .map_err(|_| STAGE_ERROR)?
        .unknown_count
        > 0
    {
        return Err("Reconcile unknown submitted liability before further dispatch; retry acknowledgement does not clear it.".into());
    }
    match &action{
        JobAction::Reselect=>return Err("Reselect source files/URLs or the export destination. Private paths are not retained as resumable instructions.".into()),
        JobAction::Generation{approval_id}=>{
            WorkerSupervisor::compiler().map_err(|_| "Configure the pinned isolated native course compiler before resuming.")?;
            rt.store.verify_content_approval(&request.course_id,approval_id).map_err(|_| "Native generation requires a new explicit content-bound approval; existing completed lessons are preserved.")?;
            let view=CourseEngine::new(&rt).plan_get(&request.course_id).map_err(|_|STAGE_ERROR)?;
            let syllabus=view.syllabus.ok_or(STAGE_ERROR)?;
            if syllabus.lessons.iter().any(|l|l.video.selected){crate::courses::media::ToolConfig::configured().map_err(|_|"Configure verified licensed local media tools before resuming selected videos.")?;}
            let current_provider=saved_config(state)?;
            if !WorkerSupervisor::compiler_provider_supported(&current_provider.provider){return Err("Native compilation requires an OpenAI-compatible saved provider (vllm, openai or nvidia); no request was submitted.".into())}
            if syllabus.provider!=public_provider(&current_provider).map_err(|_|STAGE_ERROR)?{return Err("Saved provider changed; review an amended approval.".into())}
            if let Some(key)=retry.as_ref(){if !old.tasks.iter().any(|t|&t.key==key&&matches!(t.state.as_str(),"failed"|"interrupted")){return Err("Retry selects a stopped task belonging to this exact job/approval.".into())}}
            // Attempt restarts and job ownership are claimed atomically below.
        },
        JobAction::Analysis{grant_id}=>{if retry.is_some(){return Err("Analysis retries use the saved all-section checkpoints; resume the analysis job.".into())}let grant=rt.store.analysis_grant(grant_id).map_err(|_|STAGE_ERROR)?;if grant.provider!=public_provider(&saved_config(state)?).map_err(|_|STAGE_ERROR)?{return Err("Saved provider changed; disclose and authorize analysis again.".into())}},
        JobAction::Crawl{..}=>{if retry.is_some(){return Err("Resume the finite approved crawl instead of a text task retry.".into())}},
    }
    let job=if matches!(&action,JobAction::Generation{..}){rt.store.restart_production_job(&request.course_id,request.expected_revision,&request.job_id,retry.as_deref())}else{rt.store.restart_workspace_job(&request.course_id,request.expected_revision,&request.job_id)}.map_err(|_|"Cannot resume: stale ownership, another active job, failed tasks or a previously submitted request requires explicit acknowledged retry/reconciliation.")?;
    if let JobAction::Crawl { crawl_id } = action {
        launch_crawl(&rt, job.clone(), crawl_id)
    } else {
        launch_inference(&rt, state.db.clone(), job.clone(), action)
    }
    Ok(job)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrawlPreviewRequest {
    course_id: String,
    expected_revision: i64,
    root_url: String,
    max_pages: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrawlRequest {
    course_id: String,
    crawl_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrawlStartRequest {
    course_id: String,
    expected_revision: i64,
    crawl_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrawlApprovalRequest {
    course_id: String,
    expected_revision: i64,
    crawl_id: String,
    selected_indices: Vec<usize>,
}
#[derive(Serialize)]
pub struct CrawlView {
    plan: CrawlPlan,
    pages: Vec<CrawlPage>,
}
fn own_crawl(rt: &CourseRuntime, id: &str, crawl: &str) -> AnyResult<CrawlPlan> {
    let plan = rt.store.get_crawl(crawl)?;
    ensure!(plan.course_id == id, "crawl ownership mismatch");
    Ok(plan)
}
#[tauri::command]
pub fn course_crawl_preview(
    state: State<'_, AppState>,
    request: CrawlPreviewRequest,
) -> Result<Job, String> {
    let rt = owned_runtime(&state)?;
    let _guard = rt.workspace_request();
    if !(1..=50).contains(&request.max_pages) {
        return Err("Crawl preview accepts 1..50 pages.".into());
    }
    worker().map_err(|_| STAGE_ERROR)?;
    let job = rt
        .store
        .start_job(
            &request.course_id,
            request.expected_revision,
            "crawl",
            None,
            JobAction::Reselect,
        )
        .map_err(|_| STAGE_ERROR)?;
    rt.spawn_workspace_job(job.clone(), move |rt, cancel| async move {
        let plan = SourceCrawl::new(rt, worker()?)
            .preview_with_limit(
                &request.course_id,
                &request.root_url,
                request.max_pages,
                Duration::from_secs(180),
                cancel,
            )
            .await?;
        Ok((
            JobResult {
                crawl_id: Some(plan.id),
                ..Default::default()
            },
            None,
        ))
    });
    Ok(job)
}
#[tauri::command]
pub fn course_crawl_get(
    state: State<'_, AppState>,
    request: CrawlRequest,
) -> Result<CrawlView, String> {
    let rt = runtime(&state)?;
    let plan = own_crawl(rt, &request.course_id, &request.crawl_id).map_err(|_| STAGE_ERROR)?;
    let pages = rt
        .store
        .crawl_pages(&request.crawl_id)
        .map_err(|_| STAGE_ERROR)?;
    Ok(CrawlView { plan, pages })
}
#[tauri::command]
pub fn course_crawl_approve(
    state: State<'_, AppState>,
    request: CrawlApprovalRequest,
) -> Result<CrawlPlan, String> {
    let rt = runtime(&state)?;
    let _guard = rt.workspace_request();
    rt.store.ensure_workspace_idle().map_err(|_| STAGE_ERROR)?;
    current(rt, &request.course_id, request.expected_revision).map_err(|_| STAGE_ERROR)?;
    let plan = own_crawl(rt, &request.course_id, &request.crawl_id).map_err(|_| STAGE_ERROR)?;
    if plan.expected_revision != request.expected_revision {
        return Err("Preview is stale; create a new preview.".into());
    }
    rt.store
        .approve_crawl(&request.crawl_id, &request.selected_indices)
        .map_err(|_| STAGE_ERROR.into())
}
fn launch_crawl(rt: &Arc<CourseRuntime>, job: Job, crawl_id: String) {
    rt.spawn_workspace_job(job, move |rt, cancel| async move {
        SourceCrawl::new(rt, worker()?)
            .run(&crawl_id, Duration::from_secs(1800), cancel)
            .await?;
        Ok((
            JobResult {
                crawl_id: Some(crawl_id),
                ..Default::default()
            },
            None,
        ))
    })
}
#[tauri::command]
pub fn course_crawl_start(
    state: State<'_, AppState>,
    request: CrawlStartRequest,
) -> Result<Job, String> {
    let rt = owned_runtime(&state)?;
    let _guard = rt.workspace_request();
    let plan = own_crawl(&rt, &request.course_id, &request.crawl_id).map_err(|_| STAGE_ERROR)?;
    if plan.expected_revision != request.expected_revision || plan.approved.is_none() {
        return Err("Approve a finite current-revision crawl preview first.".into());
    }
    let action = JobAction::Crawl {
        crawl_id: request.crawl_id.clone(),
    };
    let job = rt
        .store
        .start_job(
            &request.course_id,
            request.expected_revision,
            "crawl",
            None,
            action,
        )
        .map_err(|_| STAGE_ERROR)?;
    launch_crawl(&rt, job.clone(), request.crawl_id);
    Ok(job)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaRequest {
    course_id: String,
    revision: i64,
    lesson_id: String,
    kind: String,
}
#[derive(Serialize)]
pub struct MediaData {
    mime: String,
    bytes: u64,
    data_base64: String,
}
#[tauri::command]
pub async fn course_media_get(
    state: State<'_, AppState>,
    request: MediaRequest,
) -> Result<MediaData, String> {
    use base64::Engine;
    use std::io::Read;
    let rt = owned_runtime(&state)?;
    tauri::async_runtime::spawn_blocking(move || {
        let view = CourseEngine::new(&rt)
            .lesson_get(&request.course_id, request.revision, &request.lesson_id)
            .map_err(|_| STAGE_ERROR)?;
        let media = view
            .media
            .ok_or("No verified completed video exists for this lesson.")?;
        crate::courses::media::validate_output(&rt.assets, &media).map_err(|_| STAGE_ERROR)?;
        let (reference, mime) = match request.kind.as_str() {
            "video" => (media.video, "video/mp4"),
            "captions" => (media.captions, "text/vtt"),
            "transcript" => (media.transcript, "text/plain"),
            _ => return Err("Unknown media role.".into()),
        };
        let mut bytes = vec![];
        rt.assets
            .open(&reference.artifact())
            .map_err(|_| STAGE_ERROR)?
            .take(reference.bytes + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| STAGE_ERROR)?;
        if bytes.len() as u64 != reference.bytes {
            return Err(STAGE_ERROR.into());
        }
        Ok(MediaData {
            mime: mime.into(),
            bytes: reference.bytes,
            data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
        })
    })
    .await
    .map_err(|_| STAGE_ERROR)?
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportRequest {
    course_id: String,
    expected_revision: i64,
    destination: String,
    overwrite: bool,
    allow_incomplete: bool,
    #[serde(default)]
    presentation: crate::courses::export::ExportPresentation,
}
#[tauri::command]
pub fn course_export(state: State<'_, AppState>, request: ExportRequest) -> Result<Job, String> {
    let rt = owned_runtime(&state)?;
    let _guard = rt.workspace_request();
    let c = rt.store.get(&request.course_id).map_err(|_| STAGE_ERROR)?;
    let job = rt
        .store
        .start_job(
            &request.course_id,
            request.expected_revision,
            "export",
            c.active_approval_id,
            JobAction::Reselect,
        )
        .map_err(|_| STAGE_ERROR)?;
    rt.spawn_workspace_job(job.clone(), move |rt, cancel| async move {
        let result = tokio::task::spawn_blocking(move || -> AnyResult<_> {
            ensure!(!cancel.is_cancelled(), "export cancelled");
            let result = rt.export_to_directory_with_presentation(
                &request.course_id,
                request.expected_revision,
                &PathBuf::from(request.destination),
                request.overwrite,
                request.allow_incomplete,
                request.presentation,
            )?;
            Ok(result)
        })
        .await??;
        Ok((
            JobResult {
                export_directory_label: Some(result.directory_label),
                missing_outputs: Some(result.missing_outputs),
                ..Default::default()
            },
            None,
        ))
    });
    Ok(job)
}
