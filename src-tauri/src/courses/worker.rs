//! Private, one-shot health workers. Never expose trusted_script through IPC.
use super::store::SourceWarning;
use serde::{Deserialize, Serialize};
pub const DOCLING_EXTRACTOR_VERSION: &str = "docling-2.150.1-v1";
pub const DOCLING_TABLE_EXTRACTOR_VERSION: &str =
    "docling-2.150.1-tables-v2:2a7d6c924b3cd12fb99a09280ca9c33a89c5d60b93253617d2e088c1a40374d9";
pub const AUDIO_EXTRACTOR_VERSION: &str =
    "whisper-base-en-pcm16-16k-v1:a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002";
fn basic_version() -> String {
    "basic-v1".into()
}
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{ChildStdin, ChildStdout},
    sync::{Mutex, Notify},
};

pub const INFERENCE_TIMEOUT_SECONDS: u64 = 300;
const LIMIT: usize = 65_536;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerError {
    pub code: String,
    pub message: String,
}
impl std::fmt::Display for WorkerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Isolated course worker operation failed")
    }
}
impl std::error::Error for WorkerError {}

fn error(code: &str, message: &str) -> WorkerError {
    WorkerError {
        code: code.into(),
        message: message.into(),
    }
}
#[derive(Clone, Default)]
pub struct ProbeCancellation(Arc<(AtomicBool, Notify)>);
impl ProbeCancellation {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0 .0.store(true, Ordering::SeqCst);
        self.0 .1.notify_waiters();
    }
    pub fn is_cancelled(&self) -> bool {
        self.0 .0.load(Ordering::SeqCst)
    }
    pub(crate) async fn cancelled(&self) {
        loop {
            let notified = self.0 .1.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.0 .0.load(Ordering::SeqCst) {
                return;
            }
            notified.await;
        }
    }
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProbeResult {
    pub worker: String,
    pub operations: Vec<String>,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalCapabilities {
    pub basic_documents: bool,
    pub advanced_documents: bool,
}
#[derive(Debug, Clone)]
pub struct ExtractionRequest {
    pub input_path: PathBuf,
    pub output_path: PathBuf,
    pub kind: String,
    pub sha256: String,
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourceDecodeReport {
    pub sha256: String,
    pub bytes: u64,
    pub extractor_version: String,
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExtractionReport {
    pub sections: u32,
    pub text_bytes: u64,
    pub no_text: u32,
    pub units: u32,
    #[serde(default)]
    pub warnings: Vec<SourceWarning>,
    #[serde(default = "basic_version")]
    pub extractor_version: String,
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryReport {
    pub links: u32,
    pub truncated: bool,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub base_href: Option<String>,
}
/// Private transient saved config: deliberately no Debug, Deserialize or persistence API.
#[derive(Serialize)]
pub struct ProviderConfig {
    pub provider: String,
    pub model: String,
    pub api_key: Option<String>,
    pub base_url: Option<String>,
}
#[derive(Serialize)]
pub struct InferenceInput {
    pub config: ProviderConfig,
    pub prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<bool>,
}
/// Finite inference contracts, never an arbitrary provider schema.
#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum CurriculumInput {
    Summary {
        summary_evidence_ids: Vec<String>,
    },
    Fragment {
        evidence_ids: Vec<String>,
        videos_enabled: bool,
    },
    Synthesis {
        lesson_ids: Vec<String>,
    },
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InferenceResult {
    pub content: String,
    pub usage: super::store::Usage,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub finish_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_control: Option<serde_json::Value>,
}
/// Private native input. No Debug/Deserialize: saved credentials never become artifacts.
#[derive(Serialize)]
pub struct CompilerInput {
    pub config: ProviderConfig,
    pub course_id: String,
    pub revision: i64,
    pub approval_id: String,
    pub plan: super::engine::LessonPlan,
    pub evidence: std::collections::BTreeMap<String, String>,
    pub source_hashes: std::collections::BTreeMap<String, String>,
    pub source_content_sha256: String,
    pub assignment_sha256: String,
    pub block_index: u8,
    pub max_output_tokens: u64,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompilerResult {
    pub markdown: String,
    pub usage: super::store::Usage,
    pub finish_reason: String,
    pub assignment_sha256: String,
    pub compiler_version: String,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompilerCapabilities {
    pub available: bool,
    pub version: Option<String>,
}
#[derive(Serialize)]
struct Source<'a> {
    path: &'a std::path::Path,
    kind: &'a str,
    sha256: &'a str,
}
#[derive(Serialize)]
struct Request<'a> {
    protocol: i32,
    job_id: &'a str,
    task_id: &'a str,
    attempt: i32,
    operation: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<Source<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_path: Option<&'a std::path::Path>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inference: Option<&'a InferenceInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    compiler: Option<&'a CompilerInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    curriculum: Option<&'a CurriculumInput>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Diagnostic {
    code: String,
    message: String,
}
#[derive(Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
enum Response<T> {
    #[serde(rename = "completed")]
    Completed {
        protocol: i32,
        job_id: String,
        task_id: String,
        attempt: i32,
        result: T,
    },
    #[serde(rename = "error")]
    Error {
        protocol: i32,
        job_id: String,
        task_id: String,
        attempt: i32,
        error: Diagnostic,
    },
}

enum Launch {
    Module(Option<PathBuf>),
    Script(String),
    Audio(PathBuf),
    Compiler,
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MediaAuthorization {
    protocol: u8,
    job_id: String,
    task_id: String,
    attempt: i32,
    #[serde(rename = "type")]
    kind: String,
    sequence: u32,
}
struct MediaExchange<'a> {
    #[cfg(unix)]
    directory: &'a std::fs::File,
    #[cfg(unix)]
    config: &'a str,
    cancel: &'a ProbeCancellation,
    authorize: &'a (dyn Fn() -> anyhow::Result<()> + Sync),
}
pub struct WorkerSupervisor {
    python: PathBuf,
    launch: Launch,
    source_decoder: Option<String>,
    active: Mutex<()>,
}
impl WorkerSupervisor {
    pub fn production() -> Result<Self, WorkerError> {
        if cfg!(windows) {
            return Err(unsupported());
        }
        let (python, source) = if let Some(python) = crate::commands::bundled_python_path() {
            (python, None)
        } else if cfg!(debug_assertions) {
            let sidecar = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .join("sidecar");
            let (python, _) = crate::commands::sidecar_spawn_target();
            (PathBuf::from(python), Some(sidecar.join("src")))
        } else {
            return Err(error(
                "worker_unavailable",
                "Bundled course Python is unavailable; reinstall the application",
            ));
        };
        Ok(Self {
            python,
            launch: Launch::Module(source),
            source_decoder: None,
            active: Mutex::new(()),
        })
    }
    /// Optional, separately installed compiler. Only trusted process configuration
    /// selects this executable; source/model/IPC payloads cannot supply a path.
    pub fn compiler_provider_supported(provider: &str) -> bool {
        matches!(provider, "vllm" | "openai" | "nvidia")
    }
    pub fn compiler() -> Result<Self, WorkerError> {
        if cfg!(windows) {
            return Err(unsupported());
        }
        let python = std::env::var_os("CCIE_COURSE_COMPILER_PYTHON").map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_file())
            .ok_or_else(|| error("compiler_unavailable", "Install the pinned optional course compiler separately and configure CCIE_COURSE_COMPILER_PYTHON"))?;
        Ok(Self {
            python,
            launch: Launch::Compiler,
            source_decoder: None,
            active: Mutex::new(()),
        })
    }
    pub async fn compiler_capabilities(&self) -> Result<CompilerCapabilities, WorkerError> {
        self.run(
            Request {
                protocol: 1,
                job_id: "capabilities",
                task_id: "compiler",
                attempt: 1,
                operation: "compiler_capabilities",
                source: None,
                output_path: None,
                inference: None,
                curriculum: None,
                compiler: None,
            },
            None,
            Duration::from_secs(10),
            ProbeCancellation::new(),
        )
        .await
    }
    /// Coordinator must have exclusively claimed a persisted cost submission.
    pub(crate) async fn compile_block(
        &self,
        job_id: &str,
        task_id: &str,
        attempt: i32,
        input: &CompilerInput,
        cancel: ProbeCancellation,
    ) -> Result<CompilerResult, WorkerError> {
        if matches!(self.launch, Launch::Audio(_))
            || input.block_index > 2
            || input.evidence.is_empty()
            || input.evidence.values().map(String::len).sum::<usize>() > 40_000
        {
            return Err(error(
                "worker_request",
                "Invalid bounded compiler assignment",
            ));
        }
        self.run(
            Request {
                protocol: 1,
                job_id,
                task_id,
                attempt,
                operation: "compile_block",
                source: None,
                output_path: None,
                inference: None,
                curriculum: None,
                compiler: Some(input),
            },
            None,
            Duration::from_secs(INFERENCE_TIMEOUT_SECONDS + 30),
            cancel,
        )
        .await
    }
    /// Local filesystem availability only; never probes a provider or downloads packages.
    pub fn available(&self) -> bool {
        self.python.is_file()
    }
    /// Rust-only seam: both executable and inline script must be owned/trusted by the caller.
    /// Never pass document paths, document contents or user programs here.
    pub fn trusted_script(python: PathBuf, script: String) -> Result<Self, WorkerError> {
        if cfg!(windows) {
            return Err(unsupported());
        }
        if !python.is_absolute() {
            return Err(error(
                "worker_config",
                "Trusted Python executable must be absolute",
            ));
        }
        Ok(Self {
            python,
            launch: Launch::Script(script),
            source_decoder: None,
            active: Mutex::new(()),
        })
    }
    /// Rust-only configuration: executable must be the trusted app binary (or a test harness).
    /// The model path is application configuration, never source-provided input.
    pub fn native_audio(executable: PathBuf, model: PathBuf) -> Result<Self, WorkerError> {
        if !cfg!(unix) {
            return Err(unsupported());
        }
        if !executable.is_absolute() || !model.is_absolute() {
            return Err(error(
                "worker_config",
                "Trusted audio executable and model must be absolute",
            ));
        }
        Ok(Self {
            python: executable,
            launch: Launch::Audio(model),
            source_decoder: None,
            active: Mutex::new(()),
        })
    }
    /// Rust-only operator configuration; never accept this value from source/IPC data.
    pub fn with_source_decoder(mut self, config: String) -> Result<Self, WorkerError> {
        if matches!(self.launch, Launch::Audio(_)) || config.len() > 8192 {
            return Err(error(
                "worker_config",
                "Invalid trusted source decoder configuration",
            ));
        }
        let value: serde_json::Value = serde_json::from_str(&config).map_err(|_| {
            error(
                "worker_config",
                "Invalid trusted source decoder configuration",
            )
        })?;
        if !value.is_object()
            || value.as_object().unwrap().len() != 1
            || value.get("ffmpeg").is_none()
        {
            return Err(error(
                "worker_config",
                "Invalid trusted source decoder configuration",
            ));
        }
        self.source_decoder = Some(config);
        Ok(self)
    }
    pub(crate) async fn decode_source(
        &self,
        job_id: &str,
        request: ExtractionRequest,
        deadline: Duration,
        cancel: ProbeCancellation,
    ) -> Result<SourceDecodeReport, WorkerError> {
        if self.source_decoder.is_none() || matches!(self.launch, Launch::Audio(_)) {
            return Err(error(
                "source_decode_unavailable",
                "Trusted source decoder configuration is unavailable",
            ));
        }
        if !request.input_path.is_absolute()
            || !request.output_path.is_absolute()
            || !matches!(request.kind.as_str(), "audio" | "video")
            || request.sha256.len() != 64
            || !request.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(error("worker_request", "Invalid source decoder request"));
        }
        let report: SourceDecodeReport = self
            .run(
                Request {
                    protocol: 1,
                    job_id,
                    task_id: "source_decode",
                    attempt: 1,
                    operation: "decode_source",
                    source: Some(Source {
                        path: &request.input_path,
                        kind: &request.kind,
                        sha256: &request.sha256,
                    }),
                    output_path: Some(&request.output_path),
                    inference: None,
                    curriculum: None,
                    compiler: None,
                },
                None,
                deadline,
                cancel,
            )
            .await?;
        let config: serde_json::Value = serde_json::from_str(self.source_decoder.as_ref().unwrap())
            .map_err(|_| error("worker_config", "Invalid source decoder configuration"))?;
        let expected = format!(
            "source-decode-v1-mp3-aac-pcm16-mono16k-600s:{}",
            config["ffmpeg"]["sha256"].as_str().unwrap_or("")
        );
        if report.extractor_version != expected
            || !(45..=19_265_536).contains(&report.bytes)
            || report.sha256.len() != 64
            || !report
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(error("worker_protocol", "Invalid source decoder report"));
        }
        Ok(report)
    }
    /// Coordinator-only seam: caller must first claim a persisted priced submission.
    /// Never expose config, prompt or this operation through arbitrary IPC.
    pub(crate) async fn infer(
        &self,
        job_id: &str,
        task_id: &str,
        attempt: i32,
        input: &InferenceInput,
        cancel: ProbeCancellation,
    ) -> Result<InferenceResult, WorkerError> {
        self.infer_curriculum(job_id, task_id, attempt, input, None, cancel)
            .await
    }
    /// Validate the complete private frame before accounting marks a submission.
    pub(crate) fn validate_inference_request(
        &self,
        job_id: &str,
        task_id: &str,
        attempt: i32,
        input: &InferenceInput,
        curriculum: Option<&CurriculumInput>,
    ) -> Result<(), WorkerError> {
        self.inference_request(job_id, task_id, attempt, input, curriculum)?;
        Ok(())
    }
    fn inference_request<'a>(
        &self,
        job_id: &'a str,
        task_id: &'a str,
        attempt: i32,
        input: &'a InferenceInput,
        curriculum: Option<&'a CurriculumInput>,
    ) -> Result<Request<'a>, WorkerError> {
        if let Some(context) = curriculum {
            let (ids, max_count, max_bytes) = match context {
                CurriculumInput::Summary {
                    summary_evidence_ids,
                } => (summary_evidence_ids, 8, 256),
                CurriculumInput::Fragment { evidence_ids, .. } => (evidence_ids, 8, 256),
                CurriculumInput::Synthesis { lesson_ids } => (lesson_ids, 512, 64),
            };
            if input.config.provider != "vllm"
                || input.thinking != Some(false)
                || ids.is_empty()
                || ids.len() > max_count
                || ids.iter().any(|id| {
                    id.trim().is_empty() || id.len() > max_bytes || id.chars().any(char::is_control)
                })
                || ids.iter().collect::<std::collections::BTreeSet<_>>().len() != ids.len()
            {
                return Err(error(
                    "worker_request",
                    "Invalid bounded curriculum context",
                ));
            }
        }
        if matches!(self.launch, Launch::Audio(_))
            || input.prompt.is_empty()
            || input.prompt.len() > 40_000
        {
            return Err(error("worker_request", "Invalid bounded inference request"));
        }
        let request = Request {
            protocol: 1,
            job_id,
            task_id,
            attempt,
            operation: "inference",
            source: None,
            output_path: None,
            inference: Some(input),
            compiler: None,
            curriculum,
        };
        let encoded = serde_json::to_vec(&request)
            .map_err(|_| error("worker_request", "Invalid inference frame"))?;
        if encoded.len() + 1 > LIMIT {
            return Err(error(
                "worker_request",
                "Inference frame exceeds transport bound",
            ));
        }
        Ok(request)
    }
    pub(crate) async fn infer_curriculum(
        &self,
        job_id: &str,
        task_id: &str,
        attempt: i32,
        input: &InferenceInput,
        curriculum: Option<&CurriculumInput>,
        cancel: ProbeCancellation,
    ) -> Result<InferenceResult, WorkerError> {
        let request = self.inference_request(job_id, task_id, attempt, input, curriculum)?;
        self.run(
            request,
            None,
            Duration::from_secs(INFERENCE_TIMEOUT_SECONDS + 30),
            cancel,
        )
        .await
    }
    pub(crate) async fn infer_synthesis(
        &self,
        job_id: &str,
        task_id: &str,
        attempt: i32,
        input: &InferenceInput,
        context: &CurriculumInput,
        cancel: ProbeCancellation,
    ) -> Result<InferenceResult, WorkerError> {
        self.infer_curriculum(job_id, task_id, attempt, input, Some(context), cancel)
            .await
    }
    /// Metadata-only package inspection in the isolated worker. No saved config is sent.
    pub async fn local_capabilities(&self) -> Result<LocalCapabilities, WorkerError> {
        self.run(
            Request {
                protocol: 1,
                job_id: "capabilities",
                task_id: "local",
                attempt: 1,
                operation: "capabilities",
                source: None,
                output_path: None,
                inference: None,
                curriculum: None,
                compiler: None,
            },
            None,
            Duration::from_secs(10),
            ProbeCancellation::new(),
        )
        .await
    }
    pub async fn probe(
        &self,
        job_id: &str,
        task_id: &str,
        attempt: i32,
        deadline: Duration,
        cancel: ProbeCancellation,
    ) -> Result<ProbeResult, WorkerError> {
        let result: ProbeResult = self
            .run(
                Request {
                    protocol: 1,
                    job_id,
                    task_id,
                    attempt,
                    operation: "probe",
                    source: None,
                    output_path: None,
                    inference: None,
                    curriculum: None,
                    compiler: None,
                },
                None,
                deadline,
                cancel,
            )
            .await?;
        if result.worker != "courses" || result.operations != ["probe"] {
            return Err(error("worker_protocol", "Unexpected course probe result"));
        }
        Ok(result)
    }
    /// Only Rust-owned private staged files may be supplied; never exposed as
    /// generic path execution IPC. Rust opens no-follow/nonblocking and passes
    /// only those two descriptor capabilities; stdin paths grant no authority.
    pub async fn extract(
        &self,
        job_id: &str,
        task_id: &str,
        attempt: i32,
        request: ExtractionRequest,
        deadline: Duration,
        cancel: ProbeCancellation,
    ) -> Result<ExtractionReport, WorkerError> {
        self.extraction(
            job_id, task_id, attempt, request, None, false, deadline, cancel,
        )
        .await
    }
    /// Advanced extraction is opt-in. model_dir is trusted application configuration, never stdin data.
    pub async fn extract_docling(
        &self,
        job_id: &str,
        task_id: &str,
        attempt: i32,
        request: ExtractionRequest,
        model_dir: Option<PathBuf>,
        deadline: Duration,
        cancel: ProbeCancellation,
    ) -> Result<ExtractionReport, WorkerError> {
        self.extraction(
            job_id, task_id, attempt, request, model_dir, true, deadline, cancel,
        )
        .await
    }
    /// Discover inert href strings from one retained HTML snapshot. Rust's
    /// collector, not this worker, resolves URLs and applies crawl policy.
    pub async fn discover_links(
        &self,
        job_id: &str,
        task_id: &str,
        attempt: i32,
        request: ExtractionRequest,
        deadline: Duration,
        cancel: ProbeCancellation,
    ) -> Result<DiscoveryReport, WorkerError> {
        if !request.input_path.is_absolute()
            || !request.output_path.is_absolute()
            || request.kind != "html"
            || request.sha256.len() != 64
            || !request.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(error("worker_request", "Invalid course discovery request"));
        }
        let result: DiscoveryReport = self
            .run(
                Request {
                    protocol: 1,
                    job_id,
                    task_id,
                    attempt,
                    operation: "discover_links",
                    source: Some(Source {
                        path: &request.input_path,
                        kind: &request.kind,
                        sha256: &request.sha256,
                    }),
                    output_path: Some(&request.output_path),
                    inference: None,
                    curriculum: None,
                    compiler: None,
                },
                None,
                deadline,
                cancel,
            )
            .await?;
        if result.links > 512
            || result
                .base_href
                .as_ref()
                .is_some_and(|href| href.len() > 2048)
        {
            return Err(error("worker_protocol", "Invalid course discovery result"));
        }
        Ok(result)
    }
    async fn extraction(
        &self,
        job_id: &str,
        task_id: &str,
        attempt: i32,
        request: ExtractionRequest,
        model_dir: Option<PathBuf>,
        advanced: bool,
        deadline: Duration,
        cancel: ProbeCancellation,
    ) -> Result<ExtractionReport, WorkerError> {
        let audio = request.kind == "audio";
        if !request.input_path.is_absolute()
            || !request.output_path.is_absolute()
            || (matches!(self.launch, Launch::Audio(_)) && (!audio || advanced))
            || (audio && (advanced || matches!(self.launch, Launch::Module(_))))
            || !(if audio {
                true
            } else if advanced {
                matches!(request.kind.as_str(), "pdf" | "docx" | "pptx" | "xlsx")
            } else {
                matches!(request.kind.as_str(), "pdf" | "txt" | "md" | "html")
            })
            || model_dir.as_ref().is_some_and(|p| !p.is_absolute())
            || request.sha256.len() != 64
            || !request.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(error("worker_request", "Invalid course extraction request"));
        }
        let result: ExtractionReport = self
            .run(
                Request {
                    protocol: 1,
                    job_id,
                    task_id,
                    attempt,
                    operation: if audio {
                        "extract_audio"
                    } else if advanced {
                        "extract_docling"
                    } else {
                        "extract"
                    },
                    source: Some(Source {
                        path: &request.input_path,
                        kind: &request.kind,
                        sha256: &request.sha256,
                    }),
                    output_path: Some(&request.output_path),
                    inference: None,
                    curriculum: None,
                    compiler: None,
                },
                model_dir.as_deref(),
                deadline,
                cancel,
            )
            .await?;
        if result.sections == 0
            || result.sections > 10_000
            || result.units == 0
            || result.text_bytes > 16 * 1024 * 1024
            || result.no_text > result.sections
            || (request.kind == "pdf"
                && (result.units > 2000
                    || (!advanced && result.sections < result.units)
                    || result.no_text > result.units))
            || (!advanced
                && request.kind != "pdf"
                && (result.no_text != 0 || result.text_bytes == 0))
            || !(if audio {
                result.extractor_version == AUDIO_EXTRACTOR_VERSION
            } else if advanced {
                result.extractor_version == DOCLING_EXTRACTOR_VERSION
                    || (request.kind == "pdf"
                        && result.extractor_version == DOCLING_TABLE_EXTRACTOR_VERSION)
            } else {
                result.extractor_version == "basic-v1"
            })
            || (!advanced && !audio && !result.warnings.is_empty())
            || (audio
                && (result.units > 600_000
                    || result.no_text != 0
                    || result.warnings != [SourceWarning::MachineTranscript]))
            || result.warnings.len() > 3
            || result
                .warnings
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != result.warnings.len()
            || result.text_bytes > u64::from(result.sections) * 32_768
        {
            return Err(error("worker_protocol", "Invalid course extraction counts"));
        }
        Ok(result)
    }
    /// Duplex media worker. Every authorization frame consults the live Rust owner.
    #[cfg(unix)]
    pub(crate) async fn render_media(
        &self,
        job: &str,
        task: &str,
        attempt: i32,
        scenes: &[super::media::Scene],
        directory: &std::fs::File,
        config: &super::media::ToolConfig,
        authorize: &(dyn Fn() -> anyhow::Result<()> + Sync),
        cancel: ProbeCancellation,
    ) -> Result<serde_json::Value, WorkerError> {
        if matches!(self.launch, Launch::Audio(_))
            || !valid_id(job)
            || !valid_id(task)
            || attempt <= 0
        {
            return Err(error("worker_request", "Invalid media worker identity"));
        }
        let _active = self
            .active
            .try_lock()
            .map_err(|_| error("worker_busy", "A course worker is already active"))?;
        let payload = serde_json::to_vec(&serde_json::json!({"protocol":1,"job_id":job,"task_id":task,"attempt":attempt,"operation":"media","scenes":scenes})).map_err(|_| error("worker_request", "Invalid media request"))?;
        if payload.len() + 1 > LIMIT {
            return Err(error("worker_limit", "Media request exceeds frame limit"));
        }
        let config = serde_json::to_string(config)
            .map_err(|_| error("worker_request", "Invalid media configuration"))?;
        let directory = directory
            .try_clone()
            .and_then(above_stdio)
            .map_err(|_| error("worker_io", "Cannot duplicate media directory"))?;
        let media = MediaExchange {
            directory: &directory,
            config: &config,
            cancel: &cancel,
            authorize,
        };
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(error("worker_cancelled", "Course media cancelled")),
            result = tokio::time::timeout(Duration::from_secs(900), self.exchange(payload, job, task, attempt, None, None, Some(&media), false)) => result.unwrap_or_else(|_| Err(error("worker_timeout", "Course media deadline exceeded"))),
        }
    }
    async fn run<T: serde::de::DeserializeOwned>(
        &self,
        request: Request<'_>,
        model_dir: Option<&std::path::Path>,
        deadline: Duration,
        cancel: ProbeCancellation,
    ) -> Result<T, WorkerError> {
        let Request {
            job_id,
            task_id,
            attempt,
            ..
        } = request;
        if !valid_id(job_id) || !valid_id(task_id) || attempt <= 0 {
            return Err(error("worker_request", "Invalid course task identity"));
        }
        let _active = self
            .active
            .try_lock()
            .map_err(|_| error("worker_busy", "A course worker is already active"))?;
        let payload = serde_json::to_vec(&request)
            .map_err(|_| error("worker_request", "Cannot encode course request"))?;
        if payload.len() + 1 > LIMIT {
            return Err(error("worker_limit", "Course request exceeds frame limit"));
        }
        let paths = request
            .source
            .as_ref()
            .zip(request.output_path)
            .map(|(source, output)| {
                (
                    source.path,
                    output,
                    if request.operation == "discover_links" {
                        8 * 1024 * 1024
                    } else {
                        256 * 1024 * 1024
                    },
                )
            });
        // The timer includes spawn, write, read, validation and normal worker exit.
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(error("worker_cancelled", "Course worker cancelled")),
            result = tokio::time::timeout(deadline, self.exchange(payload, job_id, task_id, attempt, paths, model_dir, None, matches!(request.operation, "inference" | "compile_block"))) => result.unwrap_or_else(|_| Err(error("worker_timeout", "Course worker deadline exceeded"))),
        }
    }
    async fn exchange<T: serde::de::DeserializeOwned>(
        &self,
        mut payload: Vec<u8>,
        job: &str,
        task: &str,
        attempt: i32,
        paths: Option<(&std::path::Path, &std::path::Path, u64)>,
        model_dir: Option<&std::path::Path>,
        media: Option<&MediaExchange<'_>>,
        inferring: bool,
    ) -> Result<T, WorkerError> {
        let files = paths
            .map(|(input, output, limit)| ExtractionFiles::open(input, output, limit))
            .transpose()?;
        let extracting = files.is_some();
        let mut command = Command::new(&self.python);
        command
            .env_clear()
            .env("LC_ALL", "C")
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()); // OwnedChild performs synchronous kill/reap, including on drop.
        if let Some(root) = model_dir {
            command.env("CCIE_COURSE_DOCLING_MODEL_DIR", root);
        }
        if let Some(config) = &self.source_decoder {
            command.env("CCIE_COURSE_SOURCE_DECODER", config);
        }
        #[cfg(unix)]
        let streams = {
            use std::os::fd::OwnedFd;
            // Explicit pipe ends above stdio avoid same-fd CLOEXEC/mapping
            // collisions when a GUI parent starts with closed 0/1/2.
            let (input_read, input_write) =
                private_pipe().map_err(|_| error("worker_io", "Cannot open course input pipe"))?;
            let (output_read, output_write) =
                private_pipe().map_err(|_| error("worker_io", "Cannot open course output pipe"))?;
            let stderr = std::fs::OpenOptions::new()
                .write(true)
                .open("/dev/null")
                .and_then(above_stdio)
                .map_err(|_| error("worker_io", "Cannot open course diagnostic sink"))?;
            command
                .stdin(Stdio::from(input_read))
                .stdout(Stdio::from(output_write))
                .stderr(Stdio::from(stderr));
            (
                std::process::ChildStdin::from(OwnedFd::from(input_write)),
                std::process::ChildStdout::from(OwnedFd::from(output_read)),
            )
        };
        #[cfg(windows)]
        if let Some(root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", root);
        }
        if !matches!(self.launch, Launch::Audio(_)) {
            command.args(["-I", "-B", "-u"]);
        }
        match &self.launch {
            Launch::Audio(model) => {
                command
                    .arg("--course-audio-worker")
                    .env("CCIE_COURSE_AUDIO_MODEL", model);
            }
            Launch::Script(script) => {
                command.arg("-c").arg(script);
            }
            Launch::Module(Some(source)) => {
                command.args(["-c", "import sys,runpy;sys.path.insert(0,sys.argv[1]);sys.argv=['ccie_sidecar.courses.worker'];runpy.run_module('ccie_sidecar.courses.worker',run_name='__main__')"]).arg(source);
            }
            Launch::Module(None) => {
                command.args(["-m", "ccie_sidecar.courses.worker"]);
            }
            Launch::Compiler => {
                command.args(["-m", "terminai_course_compiler.worker"]);
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
            if let Some(media) = media {
                use std::os::fd::AsRawFd;
                let fd = media.directory.as_raw_fd();
                command
                    .env("CCIE_COURSE_MEDIA_DIR_FD", fd.to_string())
                    .env("CCIE_COURSE_MEDIA_CONFIG", media.config);
                // SAFETY: inherited private directory capability outlives spawn.
                unsafe {
                    command.pre_exec(move || {
                        let flags = libc::fcntl(fd, libc::F_GETFD);
                        if flags < 0
                            || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0
                        {
                            return Err(std::io::Error::last_os_error());
                        }
                        Ok(())
                    });
                }
            }
            if let Some(files) = &files {
                use std::os::fd::AsRawFd;
                let descriptors = [files.input.as_raw_fd(), files.output.as_raw_fd()];
                command
                    .env("CCIE_COURSE_INPUT_FD", descriptors[0].to_string())
                    .env("CCIE_COURSE_OUTPUT_FD", descriptors[1].to_string());
                // SAFETY: Files outlive spawn/exchange. Only async-signal-safe
                // fcntl calls touch the child's copies of our two actual FDs.
                // No fixed dup2 targets can collide with Rust's spawn error pipe.
                unsafe {
                    command.pre_exec(move || {
                        for fd in descriptors {
                            let flags = libc::fcntl(fd, libc::F_GETFD);
                            if flags < 0
                                || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0
                            {
                                return Err(std::io::Error::last_os_error());
                            }
                        }
                        Ok(())
                    });
                }
            }
        }
        let child = command
            .spawn()
            .map_err(|_| error("worker_unavailable", "Cannot launch isolated course worker"))?;
        // Command retains explicit child pipe ends; close them before waiting
        // for EOF, including on cancellation and normal one-shot shutdown.
        drop(command);
        let mut owned = OwnedChild {
            child,
            unreaped: true,
        };
        #[cfg(not(unix))]
        let streams = (
            owned.child.stdin.take().unwrap(),
            owned.child.stdout.take().unwrap(),
        );
        let mut input = ChildStdin::from_std(streams.0)
            .map_err(|_| error("worker_io", "Cannot open course input pipe"))?;
        let output = ChildStdout::from_std(streams.1)
            .map_err(|_| error("worker_io", "Cannot open course output pipe"))?;
        payload.push(b'\n');
        input
            .write_all(&payload)
            .await
            .map_err(|_| error("worker_protocol", "Course worker input closed"))?;
        let mut bytes = Vec::new();
        if let Some(media) = media {
            use tokio::io::AsyncBufReadExt;
            let mut output = tokio::io::BufReader::new(output);
            let mut sequence = 0;
            loop {
                bytes.clear();
                (&mut output)
                    .take((LIMIT + 1) as u64)
                    .read_until(b'\n', &mut bytes)
                    .await
                    .map_err(|_| error("worker_protocol", "Cannot read media frame"))?;
                if bytes.len() > LIMIT || bytes.last() != Some(&b'\n') {
                    return Err(error("worker_protocol", "Invalid bounded media frame"));
                }
                let frame: serde_json::Value = serde_json::from_slice(&bytes)
                    .map_err(|_| error("worker_protocol", "Invalid media frame"))?;
                if frame.get("type").and_then(|v| v.as_str()) != Some("authorize") {
                    break;
                }
                let parsed: MediaAuthorization = serde_json::from_slice(&bytes).map_err(|_| {
                    error(
                        "worker_protocol",
                        "Invalid strict media authorization frame",
                    )
                })?;
                let frame = serde_json::to_value(parsed)
                    .map_err(|_| error("worker_protocol", "Invalid media authorization"))?;
                sequence += 1;
                let expected = serde_json::json!({"protocol":1,"job_id":job,"task_id":task,"attempt":attempt,"type":"authorize","sequence":sequence});
                if sequence > 80 || frame != expected {
                    return Err(error(
                        "worker_protocol",
                        "Invalid media authorization identity/order",
                    ));
                }
                (media.authorize)().map_err(|_| {
                    error(
                        "worker_approval",
                        "Media approval, selection or tools changed",
                    )
                })?;
                if media.cancel.is_cancelled() {
                    return Err(error(
                        "worker_cancelled",
                        "Course media cancelled before authorization",
                    ));
                }
                let mut ack = expected;
                ack["type"] = "authorized".into();
                let mut encoded = serde_json::to_vec(&ack).unwrap();
                encoded.push(b'\n');
                input
                    .write_all(&encoded)
                    .await
                    .map_err(|_| error("worker_protocol", "Media authorization pipe closed"))?;
            }
            drop(input);
            // No frames may follow the terminal result. EOF also proves worker exit.
            let mut trailing = Vec::new();
            output
                .take(1)
                .read_to_end(&mut trailing)
                .await
                .map_err(|_| error("worker_protocol", "Media worker did not close"))?;
            if !trailing.is_empty() {
                return Err(error("worker_protocol", "Unexpected media terminal data"));
            }
        } else {
            drop(input); // EOF is the one-shot worker's normal shutdown signal.
            output
                .take((LIMIT + 1) as u64)
                .read_to_end(&mut bytes)
                .await
                .map_err(|_| error("worker_protocol", "Cannot read course worker response"))?;
        }
        if bytes.len() > LIMIT {
            return Err(error("worker_limit", "Course response exceeds frame limit"));
        }
        if bytes.last() != Some(&b'\n') || bytes[..bytes.len().saturating_sub(1)].contains(&b'\n') {
            return Err(error(
                "worker_protocol",
                "Expected exactly one newline-terminated course response",
            ));
        }
        let response: Response<T> = serde_json::from_slice(&bytes)
            .map_err(|_| error("worker_protocol", "Invalid course response schema"))?;
        let (protocol, job_id, task_id, received_attempt) = match &response {
            Response::Completed {
                protocol,
                job_id,
                task_id,
                attempt,
                ..
            }
            | Response::Error {
                protocol,
                job_id,
                task_id,
                attempt,
                ..
            } => (*protocol, job_id, task_id, *attempt),
        };
        if protocol != 1 || job_id != job || task_id != task || received_attempt != attempt {
            return Err(error(
                "worker_protocol",
                "Course response identity mismatch",
            ));
        }
        owned.observe_exit().await?;
        if !owned
            .terminate()
            .map_err(|_| error("worker_exit", "Cannot reap course worker"))?
            .success()
        {
            return Err(error("worker_exit", "Course worker exited unsuccessfully"));
        }
        match response {
            Response::Completed { result, .. } => Ok(result),
            // Never forward worker-controlled diagnostics to logs/UI.
            Response::Error {
                error: diagnostic, ..
            } => {
                let _ = diagnostic.message;
                if matches!(self.launch, Launch::Audio(_)) {
                    Err(audio_error(&diagnostic.code))
                } else if extracting {
                    Err(extraction_error(&diagnostic.code))
                } else if inferring {
                    Err(inference_error(&diagnostic.code))
                } else {
                    Err(error("worker_error", "Course worker rejected the probe"))
                }
            }
        }
    }
}
// These are authority-bearing handles, unlike the request's metadata paths.
struct ExtractionFiles {
    #[cfg(unix)]
    input: std::fs::File,
    #[cfg(unix)]
    output: std::fs::File,
}
impl ExtractionFiles {
    fn open(
        input: &std::path::Path,
        output: &std::path::Path,
        max_input: u64,
    ) -> Result<Self, WorkerError> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
            let open = |path: &std::path::Path, writable| {
                let file = std::fs::OpenOptions::new()
                    .read(true)
                    .write(writable)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(path)?;
                above_stdio(file)
            };
            let input = open(input, false).map_err(|_| extraction_error("file"))?;
            let output = open(output, true).map_err(|_| extraction_error("file"))?;
            let a = input.metadata().map_err(|_| extraction_error("file"))?;
            let b = output.metadata().map_err(|_| extraction_error("file"))?;
            // SAFETY: geteuid has no preconditions or side effects.
            let uid = unsafe { libc::geteuid() };
            if !a.is_file()
                || !b.is_file()
                || a.uid() != uid
                || b.uid() != uid
                || (a.dev(), a.ino()) == (b.dev(), b.ino())
                || b.len() != 0
            {
                return Err(extraction_error("file"));
            }
            if a.len() > max_input {
                return Err(extraction_error("limit"));
            }
            Ok(Self { input, output })
        }
        #[cfg(not(unix))]
        {
            let _ = (input, output, max_input);
            Err(unsupported())
        }
    }
}
#[cfg(unix)]
fn private_pipe() -> std::io::Result<(std::fs::File, std::fs::File)> {
    use std::os::fd::OwnedFd;
    let (read, write) = std::io::pipe()?;
    Ok((
        above_stdio(std::fs::File::from(OwnedFd::from(read)))?,
        above_stdio(std::fs::File::from(OwnedFd::from(write)))?,
    ))
}
#[cfg(unix)]
fn above_stdio(file: std::fs::File) -> std::io::Result<std::fs::File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    if file.as_raw_fd() >= 3 {
        return Ok(file);
    }
    // A GUI parent may start with closed stdio. Move caps above 2 before
    // Command installs child stdio; never reserve a fixed descriptor number.
    let fd = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: successful fcntl returns a new, uniquely owned descriptor.
    Ok(unsafe { std::fs::File::from_raw_fd(fd) })
}
// Only our owned protocol vocabulary selects trusted user-facing diagnostics.
// Neither arbitrary worker codes nor worker messages cross this boundary.
fn inference_error(code: &str) -> WorkerError {
    let (code, message) = match code {
        "compiler_unavailable" => ("compiler_unavailable", "Pinned native compiler unavailable or assignment rejected; preserve submitted liability."),
        "provider_timeout" => ("provider_timeout", "Course provider timed out; reconcile submitted request liability before retrying."),
        "provider_authentication" => ("provider_authentication", "Course provider authentication failed; review saved credentials."),
        "provider_rate_limited" => ("provider_rate_limited", "Course provider rate limit reached; reconcile submitted request liability before retrying."),
        "provider_unavailable" => ("provider_unavailable", "Course provider is unavailable; reconcile submitted request liability before retrying."),
        "provider_rejected" => ("provider_rejected", "Course provider rejected the request; review saved configuration."),
        _ => ("provider_error", "Course provider request failed; reconcile submitted request liability before retrying."),
    };
    error(code, message)
}
fn audio_error(code: &str) -> WorkerError {
    let (code, message) = match code {
        "assets" => (
            "audio_assets",
            "Verified local Whisper base.en model is required",
        ),
        "format" => (
            "audio_format",
            "Audio import requires PCM16 mono 16000 Hz RIFF/WAVE",
        ),
        "empty" => (
            "audio_empty",
            "No readable speech: import a clearer recording",
        ),
        "limit" => (
            "audio_limit",
            "Audio exceeds the ten-minute PCM input limit",
        ),
        "structure" => (
            "audio_structure",
            "Transcription has invalid text or timestamps",
        ),
        "transcription" => ("audio_transcription", "Local speech transcription failed"),
        "file" | "hash" | "protocol" => return extraction_error(code),
        _ => ("worker_error", "Course audio worker rejected the request"),
    };
    error(code, message)
}
fn extraction_error(code: &str) -> WorkerError {
    let (code, message) = match code {
        "source_decode" => (
            "source_decode",
            "Source decoding failed; check supported media and trusted decoder configuration",
        ),
        "dependency" => (
            "extract_dependency",
            "Advanced extraction is not installed: enable the optional Docling dependencies",
        ),
        "assets" => (
            "extract_assets",
            "Advanced PDF extraction requires verified local Docling OCR/layout assets",
        ),
        "structure" => (
            "extract_structure",
            "Document structure could not be safely located; import a supported document",
        ),
        "archive" => (
            "extract_archive",
            "Office archive is invalid or exceeds safe expansion limits",
        ),
        "format" => (
            "extract_format",
            "Unsupported or mismatched advanced document format",
        ),
        "encrypted" => (
            "extract_encrypted",
            "Encrypted PDF: import an unlocked copy",
        ),
        "pdf" => (
            "extract_pdf",
            "Invalid or unreadable PDF: import a valid unlocked PDF",
        ),
        "text" => (
            "extract_text",
            "Invalid text encoding or NUL bytes: import UTF-8 text without NUL bytes",
        ),
        "empty" => (
            "extract_empty",
            "No extractable text: import a clearer supported document",
        ),
        "limit" => (
            "extract_limit",
            "Document exceeds extraction limits: import a smaller document",
        ),
        "file" => (
            "extract_file",
            "Cannot read or write the private extraction files: retry the import",
        ),
        "hash" => (
            "extract_hash",
            "Source integrity check failed: import the source again",
        ),
        "protocol" => (
            "extract_protocol",
            "Invalid extraction request: retry the import",
        ),
        _ => ("worker_error", "Course worker rejected the request"),
    };
    error(code, message)
}
fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}
fn unsupported() -> WorkerError {
    error("worker_unsupported", "Courses are unavailable on Windows until Job Object descendant ownership is implemented and verified (release blocker)")
}
struct OwnedChild {
    child: Child,
    unreaped: bool,
}
impl OwnedChild {
    async fn observe_exit(&mut self) -> Result<(), WorkerError> {
        #[cfg(unix)]
        loop {
            // Observe without reaping: the zombie leader reserves its PID/PGID until group cleanup.
            // Keep macOS siginfo_t's raw pointers out of the suspended future.
            let (result, exited) = {
                let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
                let result = unsafe {
                    libc::waitid(
                        libc::P_PID,
                        self.child.id(),
                        &mut info,
                        libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                    )
                };
                (result, result == 0 && unsafe { info.si_pid() } != 0)
            };
            if exited {
                return Ok(());
            }
            if result != 0 {
                let errno = std::io::Error::last_os_error().raw_os_error();
                if errno == Some(libc::ECHILD) {
                    self.unreaped = false;
                }
                if errno != Some(libc::EINTR) {
                    return Err(error(
                        "worker_exit",
                        "Cannot observe owned course worker exit",
                    ));
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        #[cfg(not(unix))]
        Err(unsupported())
    }
    fn terminate(&mut self) -> std::io::Result<std::process::ExitStatus> {
        if self.unreaped {
            #[cfg(unix)]
            unsafe {
                libc::kill(-(self.child.id() as i32), libc::SIGKILL);
            }
            let _ = self.child.kill();
            // Synchronous reap is intentional: cancellation/drop cannot depend on a live runtime.
            let status = self.child.wait();
            if status.is_ok()
                || status.as_ref().err().and_then(|e| e.raw_os_error()) == Some(libc::ECHILD)
            {
                self.unreaped = false;
            }
            status
        } else {
            Err(std::io::Error::other(
                "Course worker ownership already released",
            ))
        }
    }
}
impl Drop for OwnedChild {
    fn drop(&mut self) {
        if self.unreaped {
            let _ = self.terminate();
        }
    }
}
