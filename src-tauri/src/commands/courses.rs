//! Thin synchronous course IPC. Integrator registers these; slow jobs use the engine,
//! never the application's sequential Python sidecar request loop.
use super::AppState;
#[path = "courses_liabilities.rs"]
mod liabilities;
#[path = "courses_workspace.rs"]
mod workspace;
use crate::courses::{
    engine::{
        public_provider, CourseEngine, CoveragePage, LessonView, ManualProgress, PlanView,
        PricingPolicy, Syllabus,
    },
    runtime::CourseRuntime,
    store::{AnalysisDisclosure, Approval, Budget, Course, Intake, SourceRecord, SourceSection},
    worker::ProviderConfig,
};
pub use liabilities::*;
use serde::{Deserialize, Serialize};
use tauri::State;
pub use workspace::*;
fn runtime(state: &AppState) -> Result<&CourseRuntime, String> {
    state
        .courses
        .as_ref()
        .map(|r| r.as_ref())
        .map_err(|_| "Course runtime unavailable in this application instance.".into())
}
/// Explicit projection of legacy camelCase config; never serialize its DTO to a worker.
fn saved_config(state: &AppState) -> Result<ProviderConfig, String> {
    let saved = super::read_ai_config(&state.db.lock())
        .map_err(|_| "Saved course provider configuration could not be read.")?
        .ok_or("Configure an AI provider in Settings before authorizing course processing.")?;
    Ok(ProviderConfig {
        provider: saved.provider,
        model: saved.model,
        api_key: saved.api_key.filter(|s| !s.trim().is_empty()),
        base_url: saved.base_url.filter(|s| !s.trim().is_empty()),
    })
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseRef {
    pub course_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevisionRef {
    pub course_id: String,
    pub expected_revision: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateRequest {
    pub title: String,
    pub intake: Intake,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntakeRequest {
    pub course_id: String,
    pub expected_revision: i64,
    pub title: String,
    pub intake: Intake,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReanalysisRequest {
    pub course_id: String,
    pub expected_revision: i64,
    pub fingerprint: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanRequest {
    pub course_id: String,
    pub expected_revision: i64,
    pub intake: Intake,
    pub syllabus: Syllabus,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApproveRequest {
    pub course_id: String,
    pub expected_revision: i64,
    pub fingerprint: String,
    pub budget: Budget,
    pub provider_fingerprint: String,
    pub accept_unknown_pricing: bool,
    pub pricing: PricingPolicy,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgressRequest {
    pub course_id: String,
    pub expected_revision: i64,
    pub progress: ManualProgress,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LessonRequest {
    pub course_id: String,
    pub revision: i64,
    pub lesson_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageRequest {
    pub course_id: String,
    pub revision: i64,
    pub offset: usize,
    pub limit: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceRequest {
    pub course_id: String,
    pub source_id: String,
    pub offset: usize,
    pub limit: usize,
}
#[derive(Serialize)]
pub struct SourcePage {
    pub source: SourceRecord,
    pub sections: Vec<SourceSection>,
    pub total: usize,
}
#[tauri::command]
pub fn course_list(state: State<'_, AppState>) -> Result<Vec<Course>, String> {
    runtime(&state)?
        .store
        .list()
        .map_err(|_| "Course library could not be read.".into())
}
#[tauri::command]
pub fn course_create(state: State<'_, AppState>, request: CreateRequest) -> Result<Course, String> {
    runtime(&state)?
        .store
        .create(&request.title, request.intake)
        .map_err(|_| {
            "Course creation failed; provide a bounded title and valid study goals/time.".into()
        })
}
#[tauri::command]
pub fn course_intake_save(
    state: State<'_, AppState>,
    request: IntakeRequest,
) -> Result<Course, String> {
    let rt = runtime(&state)?;
    let _guard = rt.workspace_request();
    rt.store
        .ensure_workspace_idle()
        .map_err(|_| "Stop active course work before editing intake.")?;
    runtime(&state)?
        .store
        .save_intake(
            &request.course_id,
            request.expected_revision,
            &request.title,
            request.intake,
        )
        .map_err(|_| {
            "Course intake was not saved; refresh the revision and check the inputs.".into()
        })
}
#[tauri::command]
pub fn course_reanalysis_prepare(
    state: State<'_, AppState>,
    request: ReanalysisRequest,
) -> Result<Course, String> {
    let rt = runtime(&state)?;
    let _guard = rt.workspace_request();
    rt.store.prepare_reanalysis(
        &request.course_id,
        request.expected_revision,
        &request.fingerprint,
    ).map_err(|_| "Outline rebuild was not prepared. Refresh the approved revision, stop active work, and reconcile outstanding requests before trying again.".into())
}
#[tauri::command]
pub fn course_analysis_disclosure(
    state: State<'_, AppState>,
    request: RevisionRef,
) -> Result<AnalysisDisclosure, String> {
    let provider=public_provider(&saved_config(&state)?).map_err(|_|"Saved provider configuration is incomplete or has an unsupported destination; update Settings.")?;
    runtime(&state)?.store.analysis_disclosure(&request.course_id,request.expected_revision,provider).map_err(|_|"Analysis disclosure unavailable; import readable sources and refresh the current revision.".into())
}
#[tauri::command]
pub async fn course_plan_get(
    state: State<'_, AppState>,
    request: CourseRef,
) -> Result<PlanView, String> {
    let rt = workspace::owned_runtime(&state)?;
    tauri::async_runtime::spawn_blocking(move || {
        CourseEngine::new(&rt)
            .plan_get(&request.course_id)
            .map_err(|_| "Course syllabus could not be read or verified.".into())
    })
    .await
    .map_err(|_| "Course syllabus read interrupted.")?
}
#[tauri::command]
pub fn course_plan_save(
    state: State<'_, AppState>,
    request: PlanRequest,
) -> Result<Course, String> {
    let rt = runtime(&state)?;
    let _guard = rt.workspace_request();
    rt.store
        .ensure_workspace_idle()
        .map_err(|_| "Stop active course work before editing the syllabus.")?;
    CourseEngine::new(runtime(&state)?).plan_save(&request.course_id,request.expected_revision,request.intake,request.syllabus).map_err(|_|"Syllabus was not saved; refresh the revision and verify lesson evidence, coverage, dependencies and video opt-in.".into())
}
#[tauri::command]
pub fn course_plan_approve(
    state: State<'_, AppState>,
    request: ApproveRequest,
) -> Result<Approval, String> {
    let rt = runtime(&state)?;
    let _guard = rt.workspace_request();
    rt.store
        .ensure_workspace_idle()
        .map_err(|_| "Stop active course work before approving production.")?;
    let provider = public_provider(&saved_config(&state)?)
        .map_err(|_| "Saved provider configuration is invalid.")?;
    if provider.config_fingerprint != request.provider_fingerprint {
        return Err("Saved provider changed; review the disclosure again.".into());
    }
    let engine = CourseEngine::new(runtime(&state)?);
    let view = engine
        .plan_get(&request.course_id)
        .map_err(|_| "Syllabus could not be verified.")?;
    if !request.accept_unknown_pricing
        && view
            .syllabus
            .as_ref()
            .is_some_and(|s| !s.production_estimate.known)
    {
        return Err("Acknowledge the unknown estimate and supply an explicit tariff or acknowledged no-provider-charge policy.".into());
    }
    engine.plan_approve(&request.course_id,request.expected_revision,&request.fingerprint,&provider.config_fingerprint,request.budget,request.pricing).map_err(|_|"Approval failed; verify current revision, complete coverage, explicit pricing and cumulative course budget.".into())
}
#[tauri::command]
pub async fn course_coverage_get(
    state: State<'_, AppState>,
    request: CoverageRequest,
) -> Result<CoveragePage, String> {
    let rt = workspace::owned_runtime(&state)?;
    tauri::async_runtime::spawn_blocking(move||CourseEngine::new(&rt).coverage_get(&request.course_id,request.revision,request.offset,request.limit).map_err(|_|"Coverage unavailable; verify course/revision ownership, artifact integrity and pagination (limit 1..100).".into()))
        .await.map_err(|_|"Coverage read interrupted.")?
}
#[tauri::command]
pub async fn course_lesson_get(
    state: State<'_, AppState>,
    request: LessonRequest,
) -> Result<LessonView, String> {
    let rt = workspace::owned_runtime(&state)?;
    tauri::async_runtime::spawn_blocking(move||CourseEngine::new(&rt)
        .lesson_get(&request.course_id, request.revision, &request.lesson_id)
        .map_err(|_| "Lesson is incomplete or its approved evidence/support artifacts could not be verified.".into()))
        .await.map_err(|_|"Lesson read interrupted.")?
}
#[tauri::command]
pub async fn course_lesson_review_save(
    state: State<'_, AppState>,
    request: crate::courses::store::ReviewRequest,
) -> Result<LessonView, String> {
    let rt = workspace::owned_runtime(&state)?;
    tauri::async_runtime::spawn_blocking(move || {
        let engine = CourseEngine::new(&rt);
        engine.lesson_review_save(&request)?;
        engine.lesson_get(&request.target.course_id, request.target.revision, &request.target.lesson_id)
    }).await.map_err(|_|"Review operation interrupted; reload the lesson before retrying.")?
        .map_err(|_:anyhow::Error|"Review was not confirmed. Reload the current lesson, compare its source evidence, acknowledge review and describe any correction. An active operation or stale review/content can block the decision.".into())
}
#[tauri::command]
pub fn course_progress_save(
    state: State<'_, AppState>,
    request: ProgressRequest,
) -> Result<ManualProgress, String> {
    runtime(&state)?.store.save_reading_progress(&request.course_id,request.expected_revision,request.progress).map_err(|_|"Reading progress was not saved; refresh the revision and select known lessons and a position from 0 to 1.".into())
}
#[tauri::command]
pub async fn course_source_get(
    state: State<'_, AppState>,
    request: SourceRequest,
) -> Result<SourcePage, String> {
    let rt = workspace::owned_runtime(&state)?;
    tauri::async_runtime::spawn_blocking(move || {
        let store = &rt.store;
        if !(1..=100).contains(&request.limit)
            || request.offset > 9_007_199_254_740_991usize
            || !store
                .owns_source(&request.course_id, &request.source_id)
                .map_err(|_| "Source ownership could not be verified.")?
        {
            return Err("Source unavailable for this course or invalid pagination.".into());
        }
        let source = store
            .get_source(&request.source_id)
            .map_err(|_| "Source metadata unavailable.")?;
        let sections = store
            .get_source_sections(&request.source_id)
            .map_err(|_| "Retained source sections unavailable.")?;
        let total = sections.len();
        Ok(SourcePage {
            source,
            sections: sections
                .into_iter()
                .skip(request.offset)
                .take(request.limit)
                .collect(),
            total,
        })
    })
    .await
    .map_err(|_| "Source inventory read interrupted.")?
}
