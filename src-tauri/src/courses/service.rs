//! Native workspace projections. Getters never initiate provider or source processing.
use super::{
    engine::{
        lesson_task_key, ArtifactRef, AssetRole, CourseEngine, Lesson, MediaOutput, OutputAsset,
        Syllabus, Validation, ValidationState,
    },
    runtime::CourseRuntime,
    worker::ProbeCancellation,
};
use super::{
    engine::{CourseOutput, ManualProgress},
    store::{CostSummary, Course, SourceRecord, TaskKind},
};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::{future::Future, sync::Arc};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Cancelling,
    Cancelled,
    Interrupted,
    Failed,
    NeedsReview,
    Completed,
}
impl JobState {
    pub fn active(&self) -> bool {
        matches!(self, Self::Running | Self::Cancelling)
    }
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Cancelling => "cancelling",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
            Self::Failed => "failed",
            Self::NeedsReview => "needs_review",
            Self::Completed => "completed",
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum JobAction {
    Reselect,
    Analysis { grant_id: String },
    Generation { approval_id: String },
    Crawl { crawl_id: String },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskView {
    pub key: String,
    pub attempt: i32,
    pub kind: TaskKind,
    pub state: String,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportResult {
    pub index: usize,
    pub source_id: Option<String>,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct JobResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import_results: Option<Vec<ImportResult>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crawl_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export_directory_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing_outputs: Option<Vec<String>>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub course_id: String,
    pub revision: i64,
    pub approval_id: Option<String>,
    pub kind: String,
    pub state: JobState,
    pub sequence: u64,
    pub stage: String,
    pub completed_items: usize,
    pub total_items: Option<usize>,
    pub tasks: Vec<TaskView>,
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<JobResult>,
}
#[derive(Serialize)]
pub struct CourseDetail {
    pub course: Course,
    pub state: String,
    pub sources: Vec<SourceRecord>,
    pub jobs: Vec<Job>,
    pub costs: CostSummary,
    pub progress: ManualProgress,
    pub outputs: Option<CourseOutput>,
    pub blockers: Vec<String>,
    pub content_approval_bound: bool,
}

// Persist only fixed diagnostics: arbitrary error text can contain source data or secrets.
fn safe_job_error(error: &anyhow::Error) -> &'static str {
    for cause in error.chain() {
        if let Some(worker) = cause.downcast_ref::<super::worker::WorkerError>() {
            return match worker.code.as_str() {
                "provider_timeout" | "worker_timeout" => "The provider did not complete within the configured inference deadline. Completed work is retained; no automatic retry was made.",
                "provider_authentication" => "The provider rejected the saved credentials. Check provider settings before retrying.",
                "provider_rate_limited" => "The provider rate-limited the request. No automatic retry was made.",
                "provider_unavailable" => "The configured provider is unavailable or could not be reached.",
                "provider_rejected" => "The provider rejected the inference request. Check model and provider compatibility.",
                "compiler_unavailable" => "The pinned isolated native course compiler is unavailable or rejected its assignment. Completed blocks are preserved; no legacy writer fallback was used.",
                "worker_limit" | "worker_protocol" => "The isolated provider response exceeded its bounded transport or did not match the required protocol.",
                _ => "The isolated provider operation failed. Check the configured model and local worker environment before retrying.",
            };
        }
        if cause.is::<serde_json::Error>() {
            return "Course data did not match the required JSON structure. Review the failed stage before explicitly retrying; completed work and charges remain recorded.";
        }
        match cause.to_string().as_str() {
            "legacy analysis checkpoints require a new analysis authorization; historical receipts are preserved" => return "This analysis uses an older source-grounding contract. Start a newly authorized outline analysis; historical checkpoints, completed lessons and charges are preserved.",
            "uncertain source role requires review and new analysis authorization" => return "A readable source section could not be classified reliably as teaching or navigation. Review the retained source and start a newly authorized analysis; no proposed outline was saved.",
            "analysis did not account for each ordered source section" => return "The provider did not return complete, unique summaries for the exact requested source evidence IDs with valid grounding roles. Completed work and charges remain recorded; inspect provider structured-output support before explicitly retrying.",
            "native compiler assessment content rejected; explicit inspection/retry required" => return "The native writer returned assessment content instead of teaching. Review the saved block and remove quizzes, tests, exercises or answer prompts before explicitly retrying; completed blocks and request accounting are preserved.",
            "native compiler active markup rejected; explicit inspection/retry required" => return "The native writer returned unsafe active markup. Review the saved block and use plain Markdown or fenced code instead of executable markup before explicitly retrying; completed blocks and request accounting are preserved.",
            "native compiler malformed code fence; explicit inspection/retry required" => return "The native writer returned a malformed code fence. Review the saved block for matching opening and closing fences before explicitly retrying; completed blocks and request accounting are preserved.",
            "native compiler prohibited output rejected; explicit inspection/retry required" => return "The native writer returned prohibited content under the legacy safety check. Inspect the saved block for assessment content or active markup before explicitly retrying; completed blocks and request accounting are preserved.",
            "native block belongs to another compiler assignment" => return "The saved native block does not match the pinned compiler version or approved assignment. Check compiler installation and approval bindings before explicitly retrying; the rejected block was not marked complete and request accounting is preserved.",
            "native compiler output incomplete; explicit inspection/retry required" => return "The native writer did not produce a complete safe teaching block. Inspect the saved result before explicitly retrying; completed blocks and request accounting are preserved.",
            "provider curriculum contract invalid; resume explicitly to retry" => return "The provider did not satisfy the structured source-role or curriculum coverage contract. Completed work and request accounting are retained; review provider structured-output support before explicitly resuming.",
            "invalid bounded curriculum fragment" => return "The model returned a curriculum fragment outside the required lesson-count or synopsis bounds.",
            "invalid whole-course synthesis" => return "The model returned invalid lesson ordering or course metadata. The previous saved syllabus has not been replaced.",
            "lesson has unsupported content; explicit review/revision required" => return "Source-evidence validation rejected unsupported lesson content. Nothing was marked complete; review the saved evidence report before retrying.",
            "foreign or invalid curriculum evidence" => return "The model returned curriculum evidence IDs that were unknown, empty or duplicated.",
            "curriculum omitted a readable source section" => return "The model curriculum omitted a readable source section; whole-source coverage was not accepted.",
            "invalid lesson plan" => return "The model returned a lesson plan with invalid title, duration, objectives or prerequisites.",
            "video selection lacks opt-in, rationale or duration" => return "The model selected video without the required opt-in, rationale or duration.",
            "provider output incomplete; resume explicitly to retry"
            | "provider output incomplete; explicit retry required"
            | "incomplete provider output; explicit retry required" => return "The provider marked its response incomplete. Review the failed stage before explicitly resuming; the submitted request remains accounted for.",
            _ => {}
        }
    }
    "Course stage stopped. Check source/backend availability, current provider/approval, explicit pricing, budget and outstanding liability; reselect inputs or explicitly resume/retry. Submitted work may still charge."
}

struct Running {
    runtime: Arc<CourseRuntime>,
    job: Job,
}
impl Drop for Running {
    fn drop(&mut self) {
        if let Some(cancel) = self.runtime.controls.lock().remove(&self.job.id) {
            cancel.cancel();
        }
        // Only a still-active record is interrupted; successful completion is immutable.
        let _ = self.runtime.store.finish_job(
            &self.job.course_id,
            &self.job.id,
            JobState::Interrupted,
            Some("Course coordinator stopped. Review liability before explicit resume.".into()),
            None,
            None,
        );
    }
}
impl CourseRuntime {
    /// Called on the native exit thread, not a Tokio executor thread. Stop pending
    /// dispatch and allow owned child guards to reap process groups before process exit.
    pub fn shutdown_workspace(&self) -> bool {
        {
            let _guard = self.workspace_request();
            self.closing
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        for cancel in self.controls.lock().values() {
            cancel.cancel();
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !self.controls.lock().is_empty() {
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        true
    }
    pub fn cancel_workspace(&self, id: &str, job_id: &str) -> Result<Job> {
        let _guard = self.workspace_request();
        let controls = self.controls.lock();
        self.store.job(id, job_id)?;
        let cancel = controls
            .get(job_id)
            .ok_or_else(|| anyhow::anyhow!("job has stopped; refresh authoritative state"))?;
        let job = self.store.cancel_workspace_job(id, job_id)?;
        cancel.cancel();
        Ok(job)
    }
    pub fn spawn_workspace_job<F>(
        self: &Arc<Self>,
        job: Job,
        run: impl FnOnce(Arc<Self>, ProbeCancellation) -> F + Send + 'static,
    ) where
        F: Future<Output = Result<(JobResult, Option<CourseOutput>)>> + Send + 'static,
    {
        if self.closing.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = self.store.finish_job(
                &job.course_id,
                &job.id,
                JobState::Cancelled,
                Some("Application is shutting down; no course work was dispatched.".into()),
                None,
                None,
            );
            return;
        }
        let cancel = ProbeCancellation::new();
        self.controls.lock().insert(job.id.clone(), cancel.clone());
        let running = Running {
            runtime: self.clone(),
            job,
        };
        tauri::async_runtime::spawn(async move {
            let result = run(running.runtime.clone(), cancel.clone()).await;
            let (state, error, result, output) = match result {
                Ok((result, output)) => (
                    if output.as_ref().is_some_and(|o| {
                        !o.missing_outputs.is_empty()
                            || o.validation.state != ValidationState::Passed
                    }) {
                        JobState::NeedsReview
                    } else {
                        JobState::Completed
                    },
                    None,
                    Some(result),
                    output,
                ),
                Err(error) => (
                    if cancel.is_cancelled() {
                        JobState::Cancelled
                    } else {
                        JobState::Failed
                    },
                    Some(safe_job_error(&error).into()),
                    None,
                    None,
                ),
            };
            let _ = running.runtime.store.finish_job(
                &running.job.course_id,
                &running.job.id,
                state,
                error,
                result,
                output.as_ref(),
            );
        });
    }
    /// Reconstruct from verified approved task bindings, not a stale persisted readiness flag.
    pub fn output_snapshot(&self, id: &str) -> Result<Option<CourseOutput>> {
        let c = self.store.get(id)?;
        let Some(approval_id) = c.active_approval_id.clone() else {
            return Ok(None);
        };
        let approval = self.store.approval(&approval_id)?;
        ensure!(
            approval.course_id == id
                && approval.revision == c.revision
                && approval.fingerprint == c.fingerprint,
            "approval ownership changed"
        );
        let review_version = self.store.lesson_review_version(id, c.revision)?;
        let syllabus: Syllabus = serde_json::from_value(approval.plan)?;
        let engine = CourseEngine::new(self);
        // Revalidate whole-source coverage and artifact ownership before projecting output.
        engine.coverage_get(id, c.revision, 0, 1)?;
        let mut assets = vec![
            OutputAsset {
                role: AssetRole::Analysis,
                lesson_id: None,
                artifact: syllabus.analysis_manifest.clone(),
                mime: "application/json".into(),
            },
            OutputAsset {
                role: AssetRole::Coverage,
                lesson_id: None,
                artifact: syllabus.coverage.clone(),
                mime: "application/json".into(),
            },
        ];
        let mut missing = vec![];
        for lesson in &syllabus.lessons {
            match engine.lesson_get(id, c.revision, &lesson.id) {
                Ok(view) => {
                    let binding = self.store.completed_binding_at(
                        id,
                        c.revision,
                        &lesson_task_key(&lesson.id),
                    )?;
                    let asset = binding
                        .assets
                        .iter()
                        .find(|a| a.name == "lesson")
                        .ok_or_else(|| anyhow::anyhow!("lesson artifact missing"))?;
                    assets.push(OutputAsset {
                        role: AssetRole::Lesson,
                        lesson_id: Some(lesson.id.clone()),
                        artifact: ArtifactRef {
                            sha256: asset.sha256.clone(),
                            bytes: asset.bytes,
                        },
                        mime: "application/json".into(),
                    });
                    if view.validation.state != ValidationState::Passed {
                        missing.push(format!("{}:support_review", lesson.id));
                    }
                    if lesson.video.selected {
                        match view.media {
                            Some(media) => {
                                super::media::validate_output(&self.assets, &media)?;
                                for (role, artifact, mime) in [
                                    (AssetRole::Video, media.video, "video/mp4"),
                                    (AssetRole::Captions, media.captions, "text/vtt"),
                                    (AssetRole::Transcript, media.transcript, "text/plain"),
                                ] {
                                    assets.push(OutputAsset {
                                        role,
                                        lesson_id: Some(lesson.id.clone()),
                                        artifact,
                                        mime: mime.into(),
                                    });
                                }
                            }
                            None => {
                                for role in ["video", "captions", "transcript"] {
                                    missing.push(format!("{}:{role}", lesson.id));
                                }
                            }
                        }
                    }
                }
                Err(_) => missing.push(format!("{}:lesson_or_validation", lesson.id)),
            }
        }
        let costs = self.store.cost_summary(id)?;
        if costs.unknown_count > 0
            || costs.held_micros > 0
            || self.store.costs_get(id, c.revision)?.iter().any(|e| {
                matches!(
                    e.state,
                    super::store::CostState::Held
                        | super::store::CostState::Submitted
                        | super::store::CostState::Unknown
                )
            })
            || costs.remaining_micros.is_some_and(|v| v < 0)
        {
            missing.push("cost_liability_requires_reconciliation_or_amended_budget".into());
        }
        for asset in &assets {
            self.assets.verify(&asset.artifact.artifact())?;
        }
        ensure!(
            self.store.lesson_review_version(id, c.revision)? == review_version,
            "Lesson reviews changed during readiness snapshot; refresh"
        );
        Ok(Some(CourseOutput {
            schema_version: 1,
            course_id: id.into(),
            revision: c.revision,
            approval_id,
            fingerprint: c.fingerprint,
            assets,
            validation: Validation {
                state: if missing.is_empty() {
                    ValidationState::Passed
                } else {
                    ValidationState::NeedsReview
                },
                checks: vec!["verified active-revision artifact bindings".into()],
                issues: vec![
                    "Automated/model support checks cannot guarantee factual accuracy.".into(),
                ],
            },
            missing_outputs: missing,
        }))
    }
    pub fn detail(&self, id: &str) -> Result<CourseDetail> {
        // Files are verified without a DB lock. Never combine one revision's
        // intake/progress with another revision's sources or readiness.
        for _ in 0..3 {
            let detail = self.detail_snapshot(id)?;
            let current = self.store.get(id)?;
            if current.revision == detail.course.revision
                && current.fingerprint == detail.course.fingerprint
                && current.active_approval_id == detail.course.active_approval_id
            {
                return Ok(detail);
            }
        }
        anyhow::bail!("course changed during snapshot; refresh after the active import")
    }
    fn detail_snapshot(&self, id: &str) -> Result<CourseDetail> {
        let course = self.store.get(id)?;
        let jobs = self.store.workspace_jobs(id)?;
        let costs = self.store.cost_summary(id)?;
        let progress = self.store.reading_progress(id)?;
        let mut blockers = vec![];
        let outputs = match self.output_snapshot(id) {
            Ok(output) => output,
            Err(_) => {
                blockers.push("Approved output/evidence integrity failed; regenerate or review the affected revision.".into());
                None
            }
        };
        if let Some(output) = &outputs {
            blockers.extend(output.missing_outputs.clone());
        }
        let current = jobs.iter().find(|j| j.revision == course.revision);
        let state = if let Some(job) = current.filter(|j| j.state.active()) {
            match job.kind.as_str() {
                "import" | "crawl" => "importing",
                "analysis" => "analyzing",
                "generation" => "generating",
                _ => "validating",
            }
        } else if outputs.as_ref().is_some_and(|o| {
            o.missing_outputs.is_empty() && o.validation.state == ValidationState::Passed
        }) {
            "ready"
        } else if let Some(job) = current.filter(|j| {
            matches!(
                j.state,
                JobState::Failed | JobState::Interrupted | JobState::Cancelled
            )
        }) {
            job.state.name()
        } else if outputs.as_ref().is_some_and(|o| {
            o.validation.state == ValidationState::NeedsReview
                && o.assets.iter().any(|asset| asset.role == AssetRole::Lesson)
        }) {
            "needs_review"
        } else if course.plan.is_some() {
            "awaiting_approval"
        } else {
            "draft"
        }
        .into();
        if costs.unknown_count > 0 {
            blockers.push("Unknown submitted provider liability blocks further billable dispatch; duplicate-charge acknowledgement is not reconciliation.".into());
        }
        let content_approval_bound = course
            .active_approval_id
            .as_ref()
            .map(|approval| self.store.approval(approval))
            .transpose()?
            .is_some_and(|approval| approval.source_content_sha256.is_some());
        Ok(CourseDetail {
            content_approval_bound,
            sources: self.store.list_sources(id)?,
            course,
            state,
            jobs,
            costs,
            progress,
            outputs,
            blockers,
        })
    }
    pub fn export_snapshot(
        &self,
        id: &str,
    ) -> Result<(
        CourseOutput,
        Vec<Lesson>,
        Vec<MediaOutput>,
        Vec<super::export::ExportCitation>,
    )> {
        let output = self
            .output_snapshot(id)?
            .ok_or_else(|| anyhow::anyhow!("approve production before exporting"))?;
        let engine = CourseEngine::new(self);
        let mut lessons = vec![];
        let mut media = vec![];
        for asset in output.assets.iter().filter(|a| a.role == AssetRole::Lesson) {
            let view = engine.lesson_get(
                id,
                output.revision,
                asset
                    .lesson_id
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("lesson identity missing"))?,
            )?;
            lessons.push(view.lesson);
            if let Some(m) = view.media {
                media.push(m);
            }
        }
        let mut evidence = vec![];
        for source in self.store.revision_sources(id, output.revision)? {
            for section in self.store.get_source_sections(&source.id)? {
                evidence.push(super::export::ExportCitation {
                    evidence_id: source.evidence_id(section.ordinal),
                    source_title: source.metadata.title.clone(),
                    locator: section.locator,
                    origin: source.metadata.origin.clone(),
                    warnings: source.metadata.warnings.clone(),
                });
            }
        }
        Ok((output, lessons, media, evidence))
    }
    /// The native chooser selects an EXISTING parent folder. Never replace that
    /// user directory; publish into a deterministic course/revision child instead.
    pub fn export_to_directory(
        &self,
        id: &str,
        revision: i64,
        parent: &std::path::Path,
        overwrite: bool,
        allow_incomplete: bool,
    ) -> Result<super::export::ExportResult> {
        self.export_to_directory_with_presentation(
            id,
            revision,
            parent,
            overwrite,
            allow_incomplete,
            super::export::ExportPresentation::Pages,
        )
    }

    pub fn export_to_directory_with_presentation(
        &self,
        id: &str,
        revision: i64,
        parent: &std::path::Path,
        overwrite: bool,
        allow_incomplete: bool,
        presentation: super::export::ExportPresentation,
    ) -> Result<super::export::ExportResult> {
        let _slot = self
            .active_job
            .try_lock()
            .map_err(|_| anyhow::anyhow!("finish the active course operation before exporting"))?;
        ensure!(
            parent.is_absolute() && parent.is_dir(),
            "select an existing export parent folder"
        );
        let c = self.store.get(id)?;
        ensure!(c.revision == revision, "stale export revision");
        uuid::Uuid::parse_str(&c.id)?;
        let (output, lessons, media, evidence) = self.export_snapshot(id)?;
        let mut reviews = Vec::new();
        for lesson in &lessons {
            if let Some(review) = CourseEngine::new(self)
                .lesson_get(id, revision, &lesson.id)?
                .review
            {
                reviews.push(review);
            }
        }
        let current = self.store.get(id)?;
        ensure!(
            current.revision == output.revision
                && current.active_approval_id.as_deref() == Some(output.approval_id.as_str())
                && current.fingerprint == output.fingerprint,
            "Course changed before export"
        );
        let destination = parent.join(format!("course-{}-r{}", c.id, revision));
        super::export::export_course_with_presentation(
            &self.assets,
            &output,
            &lessons,
            &media,
            &evidence,
            &reviews,
            &destination,
            overwrite,
            allow_incomplete,
            presentation,
        )
    }
}
