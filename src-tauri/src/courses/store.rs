//! Durable course drafts, immutable approvals and attempt-owned task checkpoints.
use anyhow::{bail, ensure, Context, Result};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use uuid::Uuid;

#[path = "store/budget.rs"]
mod budget;
pub use budget::{CostEntry, CostState, CostSummary, Usage};
#[path = "store/assets.rs"]
mod assets;
pub use assets::{CompletedAssets, TaskAsset};
#[path = "store/sources.rs"]
mod sources;
pub use sources::{
    Locator, SectionStatus, SourceDraft, SourceKind, SourceOrigin, SourceQuality, SourceRecord,
    SourceSection, SourceWarning,
};

#[path = "store/crawl.rs"]
mod crawl;
#[path = "store/learning.rs"]
mod learning;
#[path = "store/reviews.rs"]
mod reviews;
#[path = "store/workspace.rs"]
mod workspace;
pub use crawl::{CrawlPage, CrawlPlan, CrawlStatus, CRAWL_BUDGET};
pub use learning::{AnalysisAuthorization, AnalysisDisclosure, AnalysisGrant};
pub use reviews::{LessonReview, ReviewDecision, ReviewRequest, ReviewTarget};

const MAX_JSON: usize = 256 * 1024;
// Two payloads plus bounded UUIDs/key must fit a single MAX_JSON task record.
const MAX_TASK_PAYLOAD: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageMode {
    Concise,
    Full,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Intake {
    pub baseline: String,
    pub goals: String,
    pub study_minutes: u32,
    pub mode: CoverageMode,
    pub generate_videos: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub currency: String,
    pub limit_micros: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Course {
    pub id: String,
    pub title: String,
    pub revision: i64,
    pub intake: Intake,
    pub plan: Option<Value>,
    pub fingerprint: String,
    pub active_approval_id: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Approval {
    pub id: String,
    pub course_id: String,
    pub revision: i64,
    pub intake: Intake,
    pub plan: Value,
    pub fingerprint: String,
    pub budget: Budget,
    /// New approvals bind exact retained content. Legacy approvals remain readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_content_sha256: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Text,
    Media,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Running,
    Completed,
    Failed,
    Interrupted,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub course_id: String,
    pub revision: i64,
    pub approval_id: String,
    pub key: String,
    pub kind: TaskKind,
    pub attempt: i32,
    pub status: TaskStatus,
    pub checkpoint: Option<Value>,
    #[serde(default)]
    pub checkpoint_attempt: Option<i32>,
    pub result: Option<Value>,
}

#[derive(Clone)]
pub struct CourseStore {
    conn: Arc<Mutex<Connection>>,
}

fn bounded(value: &impl Serialize) -> Result<String> {
    let json = serde_json::to_string(value).context("serialize course record")?;
    ensure!(
        json.len() <= MAX_JSON,
        "course record exceeds 256 KiB limit"
    );
    Ok(json)
}
fn validate_intake(intake: &Intake) -> Result<()> {
    ensure!(!intake.goals.trim().is_empty(), "study goals required");
    ensure!(intake.study_minutes > 0, "positive study time required");
    bounded(intake)?;
    Ok(())
}
fn course(conn: &Connection, id: &str) -> Result<Course> {
    let (body, title, approval): (String, String, Option<String>) = conn
        .query_row(
            "SELECT r.body,c.title,c.active_approval_id FROM courses c JOIN course_revisions r
         ON r.course_id=c.id AND r.revision=c.revision WHERE c.id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .context("course not found")?;
    let mut value: Course = serde_json::from_str(&body).context("decode course revision")?;
    value.title = title;
    value.active_approval_id = approval;
    Ok(value)
}
fn task(conn: &Connection, c: &Course, key: &str) -> Result<Task> {
    let body: String = conn
        .query_row(
            "SELECT body FROM course_tasks WHERE course_id=?1 AND revision=?2 AND task_key=?3",
            params![c.id, c.revision, key],
            |r| r.get(0),
        )
        .optional()?
        .context("task not found in current course revision")?;
    serde_json::from_str(&body).context("decode course task")
}
fn write_task(conn: &Connection, t: &Task) -> Result<()> {
    conn.execute(
        "UPDATE course_tasks SET body=?4 WHERE course_id=?1 AND revision=?2 AND task_key=?3",
        params![t.course_id, t.revision, t.key, bounded(t)?],
    )?;
    Ok(())
}
fn active(conn: &Connection, c: &Course, approval_id: &str) -> Result<Approval> {
    ensure!(
        c.active_approval_id.as_deref() == Some(approval_id),
        "active matching approval required"
    );
    let body: String = conn.query_row(
        "SELECT body FROM course_approvals WHERE id=?1",
        [approval_id],
        |r| r.get(0),
    )?;
    let a: Approval = serde_json::from_str(&body)?;
    ensure!(
        a.course_id == c.id && a.revision == c.revision && a.fingerprint == c.fingerprint,
        "approval ownership or fingerprint mismatch"
    );
    Ok(a)
}
impl CourseStore {
    /// Caller supplies the application's migrated, foreign-key-enabled connection.
    pub fn new(conn: Arc<Mutex<Connection>>) -> Self {
        Self { conn }
    }
    pub fn create(&self, title: &str, intake: Intake) -> Result<Course> {
        ensure!(
            !title.trim().is_empty() && title.len() <= 512,
            "title required (maximum 512 bytes)"
        );
        validate_intake(&intake)?;
        let c = Course {
            id: Uuid::new_v4().to_string(),
            title: title.into(),
            revision: 1,
            intake,
            plan: None,
            fingerprint: String::new(),
            active_approval_id: None,
        };
        let mut conn = self.conn.lock();
        let tx = conn.transaction().context("begin course draft")?;
        tx.execute(
            "INSERT INTO courses(id,title,revision) VALUES (?1,?2,1)",
            params![c.id, c.title],
        )?;
        tx.execute(
            "INSERT INTO course_revisions VALUES (?1,1,?2)",
            params![c.id, bounded(&c)?],
        )?;
        tx.commit().context("commit course draft")?;
        Ok(c)
    }
    pub fn get(&self, id: &str) -> Result<Course> {
        course(&self.conn.lock(), id)
    }
    pub fn list(&self) -> Result<Vec<Course>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT id FROM courses ORDER BY rowid DESC")?;
        let ids = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        ids.iter().map(|id| course(&conn, id)).collect()
    }
    /// Only object/size validation here; curriculum/evidence validation belongs to Phase 3.
    pub fn save_plan(&self, id: &str, intake: Intake, plan: Value) -> Result<Course> {
        self.save_plan_checked(id, None, intake, plan)
    }
    /// IPC uses this revision-checked variant; comparison and write share one transaction.
    pub fn save_plan_at(
        &self,
        id: &str,
        expected_revision: i64,
        intake: Intake,
        plan: Value,
    ) -> Result<Course> {
        self.save_plan_checked(id, Some(expected_revision), intake, plan)
    }
    fn save_plan_checked(
        &self,
        id: &str,
        expected_revision: Option<i64>,
        intake: Intake,
        plan: Value,
    ) -> Result<Course> {
        validate_intake(&intake)?;
        ensure!(plan.is_object(), "plan must be a JSON object");
        let fingerprint = format!(
            "{:x}",
            Sha256::digest(bounded(&(&intake, &plan))?.as_bytes())
        );
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut c = course(&tx, id)?;
        ensure!(
            expected_revision.is_none_or(|revision| revision == c.revision),
            "course revision changed"
        );
        if c.fingerprint == fingerprint {
            return Ok(c);
        }
        c.revision = c
            .revision
            .checked_add(1)
            .context("course revision exhausted")?;
        let previous_revision = c.revision - 1;
        c.intake = intake;
        c.plan = Some(plan);
        c.fingerprint = fingerprint;
        c.active_approval_id = None;
        tx.execute(
            "INSERT INTO course_revisions VALUES (?1,?2,?3)",
            params![id, c.revision, bounded(&c)?],
        )?;
        sources::copy_revision_sources(&tx, id, previous_revision, c.revision)?;
        tx.execute(
            "UPDATE courses SET revision=?2,active_approval_id=NULL WHERE id=?1",
            params![id, c.revision],
        )?;
        tx.commit()?;
        Ok(c)
    }
    /// Explicitly stage reanalysis without falsifying an intake/title change.
    /// Historical approvals, tasks, artifacts and charges are never rewritten.
    /// This creates no inference authority; analysis and production need new consent.
    pub fn prepare_reanalysis(
        &self,
        id: &str,
        expected_revision: i64,
        expected_fingerprint: &str,
    ) -> Result<Course> {
        ensure!(
            expected_fingerprint.len() == 64
                && expected_fingerprint.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid expected course fingerprint"
        );
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut c = course(&tx, id)?;
        ensure!(
            c.revision == expected_revision && c.fingerprint == expected_fingerprint,
            "course revision or fingerprint changed"
        );
        let approval = c
            .active_approval_id
            .as_deref()
            .context("approved revision required for rebuild")?;
        active(&tx, &c, approval)?;
        let busy: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM course_workspace_jobs WHERE state IN ('running','cancelling'))",
            [], |row| row.get(0),
        )?;
        ensure!(!busy, "stop active course work before rebuilding");
        let liability: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM course_costs WHERE course_id=?1 AND state IN ('held','submitted','unknown') UNION ALL SELECT 1 FROM course_analysis_costs WHERE course_id=?1 AND state IN ('held','submitted','unknown'))",
            [id], |row| row.get(0),
        )?;
        ensure!(
            !liability,
            "reconcile outstanding requests before rebuilding"
        );
        let has_sources: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM course_revision_sources WHERE course_id=?1 AND revision=?2)",
            params![id, c.revision], |row| row.get(0),
        )?;
        ensure!(has_sources, "retained sources required for rebuild");
        let previous_revision = c.revision;
        c.revision = c
            .revision
            .checked_add(1)
            .context("course revision exhausted")?;
        ensure!(
            c.revision <= 9_007_199_254_740_991,
            "course revision exceeds safe integer bound"
        );
        c.plan = None;
        c.fingerprint.clear();
        c.active_approval_id = None;
        tx.execute(
            "INSERT INTO course_revisions VALUES (?1,?2,?3)",
            params![id, c.revision, bounded(&c)?],
        )?;
        sources::copy_revision_sources(&tx, id, previous_revision, c.revision)?;
        tx.execute(
            "UPDATE courses SET revision=?2,active_approval_id=NULL WHERE id=?1",
            params![id, c.revision],
        )?;
        tx.commit()?;
        Ok(c)
    }
    pub fn approve(&self, id: &str, budget: Budget) -> Result<Approval> {
        self.approve_checked(id, budget, None)
    }
    /// Priced IPC approval binds exact revision, plan, saved provider and operator tariff.
    pub fn approve_priced(
        &self,
        id: &str,
        expected_revision: i64,
        fingerprint: &str,
        provider_fingerprint: &str,
        budget: Budget,
        pricing: crate::courses::engine::PricingPolicy,
    ) -> Result<Approval> {
        pricing.validate()?;
        ensure!(
            (0..=9_007_199_254_740_991).contains(&budget.limit_micros),
            "budget exceeds safe integer bound"
        );
        ensure!(
            pricing.currency() == budget.currency,
            "pricing currency differs from budget"
        );
        self.approve_checked(
            id,
            budget,
            Some((
                expected_revision,
                fingerprint,
                provider_fingerprint,
                pricing,
            )),
        )
    }
    fn approve_checked(
        &self,
        id: &str,
        budget: Budget,
        binding: Option<(i64, &str, &str, crate::courses::engine::PricingPolicy)>,
    ) -> Result<Approval> {
        ensure!(
            budget.currency.len() == 3 && budget.currency.bytes().all(|b| b.is_ascii_uppercase()),
            "currency must be three uppercase ASCII letters"
        );
        ensure!(
            budget.limit_micros >= 0,
            "budget micros must be nonnegative"
        );
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut c = course(&tx, id)?;
        if let Some((revision, fingerprint, provider, _)) = &binding {
            ensure!(
                c.revision == *revision
                    && c.fingerprint == *fingerprint
                    && c.plan
                        .as_ref()
                        .and_then(|p| p.pointer("/provider/config_fingerprint"))
                        .and_then(Value::as_str)
                        == Some(*provider),
                "approval revision, plan or saved provider changed"
            );
        }
        budget::validate_authorization(&tx, id, &budget)?;
        let source_content_sha256 = learning::content_fingerprint(&tx, id, c.revision)?;
        let previous_revision = if let Some(ref approval_id) = c.active_approval_id {
            let a = active(&tx, &c, approval_id)?;
            if let Some(expected) = &a.source_content_sha256 {
                ensure!(expected == &source_content_sha256, "source content changed; create and explicitly approve a new source revision before reusing outputs");
            }
            // An explicit reapproval can bind legacy ID-only content without
            // changing the old record. Already bound same-budget approvals stay
            // idempotent; the normal revision-copy path preserves completed work.
            if a.budget == budget && a.source_content_sha256.is_some() {
                if let Some((_, _, _, pricing)) = &binding {
                    let body: Option<String> = tx
                        .query_row(
                            "SELECT body FROM course_production_pricing WHERE approval_id=?1",
                            [&a.id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    ensure!(
                        body.as_deref()
                            .map(serde_json::from_str::<crate::courses::engine::PricingPolicy>)
                            .transpose()?
                            .as_ref()
                            == Some(pricing),
                        "pricing change requires a new plan revision"
                    );
                }
                return Ok(a);
            }
            let previous = c.revision;
            c.revision = c
                .revision
                .checked_add(1)
                .context("course revision exhausted")?;
            c.active_approval_id = None;
            tx.execute(
                "INSERT INTO course_revisions VALUES (?1,?2,?3)",
                params![id, c.revision, bounded(&c)?],
            )?;
            Some(previous)
        } else {
            None
        };
        let a = Approval {
            id: Uuid::new_v4().to_string(),
            course_id: c.id.clone(),
            revision: c.revision,
            intake: c.intake,
            plan: c.plan.context("save a plan before approval")?,
            fingerprint: c.fingerprint,
            budget,
            source_content_sha256: Some(source_content_sha256),
        };
        tx.execute(
            "INSERT INTO course_approvals VALUES (?1,?2,?3,?4)",
            params![a.id, id, a.revision, bounded(&a)?],
        )?;
        if let Some((_, _, _, pricing)) = &binding {
            tx.execute(
                "INSERT INTO course_production_pricing VALUES (?1,?2)",
                params![a.id, bounded(pricing)?],
            )?;
        }
        tx.execute(
            "UPDATE courses SET active_approval_id=?2,revision=?3 WHERE id=?1",
            params![id, a.id, a.revision],
        )?;
        if let Some(previous) = previous_revision {
            sources::copy_revision_sources(&tx, id, previous, a.revision)?;
            let progress: Option<String> = tx
                .query_row(
                    "SELECT body FROM course_reading_progress WHERE course_id=?1 AND revision=?2",
                    params![id, previous],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(body) = progress {
                let mut progress: crate::courses::engine::ManualProgress =
                    serde_json::from_str(&body)?;
                progress.revision = a.revision;
                tx.execute(
                    "INSERT INTO course_reading_progress VALUES (?1,?2,?3)",
                    params![id, a.revision, bounded(&progress)?],
                )?;
            }
            // Plan/intake are unchanged (budget amendment or explicit legacy
            // content reapproval): completed outputs retain the same fingerprint.
            let bodies = {
                let mut stmt =
                    tx.prepare("SELECT body FROM course_tasks WHERE course_id=?1 AND revision=?2")?;
                let rows = stmt
                    .query_map(params![id, previous], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                rows
            };
            for body in bodies {
                let mut t: Task = serde_json::from_str(&body)?;
                if t.status != TaskStatus::Completed {
                    continue;
                }
                if t.key.starts_with("compiler_") {
                    let mut checkpoint = t
                        .checkpoint
                        .clone()
                        .unwrap_or_else(|| serde_json::json!({}));
                    checkpoint["copied_from"] = serde_json::json!({"approval_id":t.approval_id,"revision":t.revision,"task_key":t.key,"attempt":t.attempt});
                    t.checkpoint = Some(checkpoint);
                }
                t.revision = a.revision;
                t.approval_id = a.id.clone();
                tx.execute(
                    "INSERT INTO course_tasks VALUES (?1,?2,?3,?4,?5)",
                    params![id, t.revision, t.key, t.approval_id, bounded(&t)?],
                )?;
                assets::copy_task_assets(&tx, id, previous, a.revision, &t.key)?;
            }
        }
        tx.commit()?;
        Ok(a)
    }
    /// Authoritative check before every native dispatch and receipt replay.
    /// Never upgrades an ID-only historical approval implicitly.
    pub fn verify_content_approval(&self, id: &str, approval_id: &str) -> Result<String> {
        let conn = self.conn.lock();
        let c = course(&conn, id)?;
        let approval = active(&conn, &c, approval_id)?;
        let expected = approval.source_content_sha256.context("Native compilation requires a new explicit content-bound production approval; existing completed lessons are preserved")?;
        ensure!(
            expected == learning::content_fingerprint(&conn, id, c.revision)?,
            "retained source content changed after approval"
        );
        Ok(expected)
    }
    /// Historical native drafts bind their own immutable approval, not whichever
    /// revision is currently active. Legacy Passed readers do not require this.
    pub fn verify_revision_content(
        &self,
        id: &str,
        revision: i64,
        approval_id: &str,
    ) -> Result<()> {
        let conn = self.conn.lock();
        let body: String = conn.query_row(
            "SELECT body FROM course_approvals WHERE id=?1",
            [approval_id],
            |r| r.get(0),
        )?;
        let approval: Approval = serde_json::from_str(&body)?;
        ensure!(
            approval.course_id == id && approval.revision == revision,
            "native draft approval ownership differs"
        );
        let expected = approval
            .source_content_sha256
            .context("native draft lacks a content-bound approval")?;
        ensure!(
            expected == learning::content_fingerprint(&conn, id, revision)?,
            "retained source content changed after approval"
        );
        Ok(())
    }
    pub fn approval(&self, id: &str) -> Result<Approval> {
        let body: String = self
            .conn
            .lock()
            .query_row("SELECT body FROM course_approvals WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .optional()?
            .context("approval not found")?;
        serde_json::from_str(&body).context("decode course approval")
    }
    pub fn begin_task(
        &self,
        id: &str,
        approval_id: &str,
        key: &str,
        kind: TaskKind,
    ) -> Result<Task> {
        ensure!(
            !key.is_empty()
                && key.len() <= 128
                && key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "task key must match [A-Za-z0-9_-]{{1,128}}"
        );
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let c = course(&tx, id)?;
        let a = active(&tx, &c, approval_id)?;
        ensure!(
            kind != TaskKind::Media || a.intake.generate_videos,
            "media disabled by approval"
        );
        let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM course_tasks WHERE course_id=?1 AND revision=?2 AND task_key=?3)",params![id,c.revision,key],|r|r.get(0))?;
        if exists {
            let t = task(&tx, &c, key)?;
            ensure!(
                t.approval_id == approval_id && t.kind == kind,
                "task ownership or kind mismatch"
            );
            ensure!(
                t.status != TaskStatus::Running,
                "task attempt already claimed"
            );
            return Ok(t);
        }
        let t = Task {
            course_id: id.into(),
            revision: c.revision,
            approval_id: approval_id.into(),
            key: key.into(),
            kind,
            attempt: 1,
            status: TaskStatus::Running,
            checkpoint: None,
            checkpoint_attempt: None,
            result: None,
        };
        tx.execute(
            "INSERT INTO course_tasks VALUES (?1,?2,?3,?4,?5)",
            params![id, c.revision, key, approval_id, bounded(&t)?],
        )?;
        tx.commit()?;
        Ok(t)
    }
    pub fn get_task(&self, id: &str, key: &str) -> Result<Task> {
        let conn = self.conn.lock();
        task(&conn, &course(&conn, id)?, key)
    }
    fn update(
        &self,
        id: &str,
        approval_id: &str,
        key: &str,
        attempt: i32,
        status: TaskStatus,
        payload: Value,
    ) -> Result<Task> {
        ensure!(
            bounded(&payload)?.len() <= MAX_TASK_PAYLOAD,
            "task payload exceeds 64 KiB serialized limit"
        );
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let c = course(&tx, id)?;
        let mut t = task(&tx, &c, key)?;
        active(&tx, &c, approval_id)?;
        ensure!(
            t.approval_id == approval_id,
            "task approval ownership mismatch"
        );
        ensure!(attempt == t.attempt, "stale or wrong task attempt");
        if t.status != TaskStatus::Running {
            if t.status == status && t.result.as_ref() == Some(&payload) {
                return Ok(t);
            }
            bail!("task is not running or duplicate result conflicts");
        }
        if status == TaskStatus::Running {
            t.checkpoint_attempt = Some(attempt);
            t.checkpoint = Some(payload);
        } else {
            t.status = status;
            t.result = Some(payload);
        }
        write_task(&tx, &t)?;
        tx.commit()?;
        Ok(t)
    }
    pub fn checkpoint(
        &self,
        id: &str,
        approval_id: &str,
        key: &str,
        attempt: i32,
        payload: Value,
    ) -> Result<Task> {
        self.update(id, approval_id, key, attempt, TaskStatus::Running, payload)
    }
    pub fn complete(
        &self,
        id: &str,
        approval_id: &str,
        key: &str,
        attempt: i32,
        payload: Value,
    ) -> Result<Task> {
        self.update(
            id,
            approval_id,
            key,
            attempt,
            TaskStatus::Completed,
            payload,
        )
    }
    pub fn fail(
        &self,
        id: &str,
        approval_id: &str,
        key: &str,
        attempt: i32,
        payload: Value,
    ) -> Result<Task> {
        self.update(id, approval_id, key, attempt, TaskStatus::Failed, payload)
    }
    pub fn interrupt(
        &self,
        id: &str,
        approval_id: &str,
        key: &str,
        attempt: i32,
        payload: Value,
    ) -> Result<Task> {
        self.update(
            id,
            approval_id,
            key,
            attempt,
            TaskStatus::Interrupted,
            payload,
        )
    }
    fn restart(&self, id: &str, key: &str, approval_id: &str, from: TaskStatus) -> Result<Task> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let c = course(&tx, id)?;
        active(&tx, &c, approval_id)?;
        let mut t = task(&tx, &c, key)?;
        ensure!(
            t.approval_id == approval_id,
            "task approval ownership mismatch"
        );
        ensure!(t.status == from, "task cannot restart from current state");
        if from == TaskStatus::Failed {
            t.checkpoint = None;
            t.checkpoint_attempt = None;
        }
        t.attempt = t
            .attempt
            .checked_add(1)
            .context("task attempts exhausted")?;
        t.status = TaskStatus::Running;
        t.result = None;
        write_task(&tx, &t)?;
        tx.commit()?;
        Ok(t)
    }
    /// Startup only, before any workers exist; never call against live attempts.
    pub fn interrupt_orphan_tasks(&self) -> Result<usize> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        // ponytail: startup scan; add a status column/index if task history becomes large.
        let bodies = {
            let mut stmt = tx.prepare(
                "SELECT body FROM course_tasks WHERE json_extract(body,'$.status')='running'",
            )?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for body in &bodies {
            let mut t: Task = serde_json::from_str(body)?;
            t.status = TaskStatus::Interrupted;
            write_task(&tx, &t)?;
        }
        tx.commit()?;
        Ok(bodies.len())
    }
    pub fn retry(&self, id: &str, key: &str, approval_id: &str) -> Result<Task> {
        self.restart(id, key, approval_id, TaskStatus::Failed)
    }
    pub fn resume(&self, id: &str, key: &str, approval_id: &str) -> Result<Task> {
        self.restart(id, key, approval_id, TaskStatus::Interrupted)
    }
}
