//! Persisted workspace jobs, with exclusive dispatch and monotonic public sequences.
use super::*;
use crate::courses::{
    engine::CourseOutput,
    service::{Job, JobAction, JobResult, JobState, TaskView},
};
fn read(conn: &Connection, id: &str, job: &str) -> Result<Job> {
    let body: String = conn
        .query_row(
            "SELECT body FROM course_workspace_jobs WHERE id=?1 AND course_id=?2",
            params![job, id],
            |r| r.get(0),
        )
        .optional()?
        .context("course job not found")?;
    Ok(serde_json::from_str(&body)?)
}
fn write(conn: &Connection, job: &Job) -> Result<()> {
    ensure!(
        job.sequence < 9_007_199_254_740_991,
        "job sequence exhausted"
    );
    conn.execute("UPDATE course_workspace_jobs SET state=?3,body=?4,revision=?5 WHERE id=?1 AND course_id=?2",params![job.id,job.course_id,job.state.name(),bounded(job)?,job.revision])?;
    Ok(())
}
impl CourseStore {
    pub fn ensure_workspace_idle(&self) -> Result<()> {
        let busy: bool = self.conn.lock().query_row("SELECT EXISTS(SELECT 1 FROM course_workspace_jobs WHERE state IN ('running','cancelling'))",[],|r|r.get(0))?;
        ensure!(!busy, "another course job is active");
        Ok(())
    }
    pub fn start_job(
        &self,
        id: &str,
        revision: i64,
        kind: &str,
        approval_id: Option<String>,
        action: JobAction,
    ) -> Result<Job> {
        ensure!(
            matches!(
                kind,
                "import" | "crawl" | "analysis" | "generation" | "export"
            ),
            "invalid job kind"
        );
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let c = course(&tx, id)?;
        ensure!(c.revision == revision, "stale course revision");
        if let Some(approval) = &approval_id {
            active(&tx, &c, approval)?;
        }
        let job = Job {
            id: Uuid::new_v4().to_string(),
            course_id: id.into(),
            revision,
            approval_id,
            kind: kind.into(),
            state: JobState::Running,
            sequence: 1,
            stage: kind.into(),
            completed_items: 0,
            total_items: None,
            tasks: vec![],
            error: None,
            result: None,
        };
        tx.execute("INSERT INTO course_workspace_jobs(id,course_id,revision,state,body,action) VALUES(?1,?2,?3,'running',?4,?5)",params![job.id,id,revision,bounded(&job)?,bounded(&action)?])?;
        tx.commit()?;
        Ok(job)
    }
    pub fn job(&self, id: &str, job_id: &str) -> Result<Job> {
        let conn = self.conn.lock();
        let mut job = read(&conn, id, job_id)?;
        let previous = serde_json::to_value(&job)?;
        if job.kind == "generation" {
            let mut stmt=conn.prepare("SELECT body FROM course_tasks WHERE course_id=?1 AND revision=?2 ORDER BY task_key")?;
            let rows = stmt
                .query_map(params![id, job.revision], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let tasks = rows
                .iter()
                .map(|b| serde_json::from_str::<Task>(b))
                .collect::<serde_json::Result<Vec<_>>>()?;
            job.tasks = tasks
                .into_iter()
                .filter(|t| Some(&t.approval_id) == job.approval_id.as_ref())
                .map(|t| TaskView {
                    key: t.key,
                    attempt: t.attempt,
                    kind: t.kind,
                    state: match t.status {
                        TaskStatus::Running => "running",
                        TaskStatus::Completed => "completed",
                        TaskStatus::Failed => "failed",
                        TaskStatus::Interrupted => "interrupted",
                    }
                    .into(),
                    error: None,
                })
                .collect();
            job.completed_items = job.tasks.iter().filter(|t| t.state == "completed").count();
            job.total_items = Some(job.tasks.len());
        }
        if serde_json::to_value(&job)? != previous {
            job.sequence += 1;
            write(&conn, &job)?;
        }
        Ok(job)
    }
    pub fn workspace_jobs(&self, id: &str) -> Result<Vec<Job>> {
        let ids = {
            let conn = self.conn.lock();
            course(&conn, id)?;
            let mut stmt = conn.prepare(
                "SELECT id FROM course_workspace_jobs WHERE course_id=?1 ORDER BY rowid DESC",
            )?;
            let rows = stmt
                .query_map([id], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        ids.iter().map(|job| self.job(id, job)).collect()
    }
    pub fn finish_job(
        &self,
        id: &str,
        job_id: &str,
        state: JobState,
        error: Option<String>,
        result: Option<JobResult>,
        output: Option<&CourseOutput>,
    ) -> Result<Job> {
        ensure!(!state.active(), "terminal job state required");
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut job = read(&tx, id, job_id)?;
        ensure!(job.state.active(), "job already finished");
        if let Some(output) = output {
            ensure!(
                output.course_id == id
                    && output.revision == job.revision
                    && Some(&output.approval_id) == job.approval_id.as_ref(),
                "output ownership mismatch"
            );
        }
        if matches!(job.kind.as_str(), "import" | "crawl" | "analysis") {
            job.revision = course(&tx, id)?.revision;
        }
        job.state = if job.state == JobState::Cancelling {
            JobState::Cancelled
        } else {
            state
        };
        job.sequence += 1;
        job.error = error;
        job.result = result;
        job.stage = job.state.name().into();
        write(&tx, &job)?;
        tx.execute(
            "UPDATE course_workspace_jobs SET output=?2 WHERE id=?1",
            params![job_id, output.map(bounded).transpose()?],
        )?;
        tx.commit()?;
        Ok(job)
    }
    pub fn advance_workspace_job(
        &self,
        id: &str,
        job_id: &str,
        completed: usize,
        total: usize,
        result: JobResult,
    ) -> Result<Job> {
        ensure!(completed <= total && total <= 10000, "invalid job progress");
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut job = read(&tx, id, job_id)?;
        ensure!(
            job.state.active() && completed >= job.completed_items,
            "stale job progress"
        );
        job.sequence += 1;
        job.completed_items = completed;
        job.total_items = Some(total);
        job.result = Some(result);
        write(&tx, &job)?;
        tx.commit()?;
        Ok(job)
    }
    pub fn cancel_workspace_job(&self, id: &str, job_id: &str) -> Result<Job> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut job = read(&tx, id, job_id)?;
        ensure!(job.state.active(), "job not active");
        job.state = JobState::Cancelling;
        job.sequence += 1;
        write(&tx, &job)?;
        tx.commit()?;
        Ok(job)
    }
    pub fn recover_workspace_jobs(&self) -> Result<usize> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let rows = {
            let mut stmt = tx.prepare(
                "SELECT body FROM course_workspace_jobs WHERE state IN ('running','cancelling')",
            )?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for body in &rows {
            let mut job: Job = serde_json::from_str(body)?;
            if matches!(job.kind.as_str(), "import" | "crawl" | "analysis") {
                job.revision = course(&tx, &job.course_id)?.revision;
            }
            job.state = JobState::Interrupted;
            job.sequence += 1;
            job.error=Some("Application stopped. Review outstanding provider liability before explicit resume; reselect import/export inputs.".into());
            write(&tx, &job)?;
        }
        tx.commit()?;
        Ok(rows.len())
    }
    pub fn job_action(&self, id: &str, job_id: &str) -> Result<JobAction> {
        let conn = self.conn.lock();
        read(&conn, id, job_id)?;
        let body: String = conn.query_row(
            "SELECT action FROM course_workspace_jobs WHERE id=?1",
            [job_id],
            |r| r.get(0),
        )?;
        Ok(serde_json::from_str(&body)?)
    }
    pub fn restart_workspace_job(&self, id: &str, revision: i64, job_id: &str) -> Result<Job> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let c = course(&tx, id)?;
        let mut job = read(&tx, id, job_id)?;
        ensure!(
            c.revision == revision
                && job.revision == revision
                && !job.state.active()
                && job.state != JobState::Completed,
            "job cannot resume for this revision/state"
        );
        if let Some(approval) = &job.approval_id {
            active(&tx, &c, approval)?;
        }
        job.state = JobState::Running;
        job.sequence += 1;
        job.error = None;
        job.stage = job.kind.clone();
        write(&tx, &job)?;
        tx.commit()?;
        Ok(job)
    }
    /// Job claim and attempt changes commit together; a failed preflight cannot leave running orphans.
    pub fn restart_production_job(
        &self,
        id: &str,
        revision: i64,
        job_id: &str,
        retry: Option<&str>,
    ) -> Result<Job> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let c = course(&tx, id)?;
        let mut job = read(&tx, id, job_id)?;
        ensure!(
            job.kind == "generation"
                && c.revision == revision
                && job.revision == revision
                && !job.state.active()
                && job.state != JobState::Completed,
            "job cannot restart"
        );
        let approval = job
            .approval_id
            .as_deref()
            .context("production approval required")?;
        let approved = active(&tx, &c, approval)?;
        let costs = budget::entries(&tx, id)?;
        ensure!(
            !costs
                .iter()
                .any(|e| matches!(e.state, CostState::Submitted | CostState::Unknown)),
            "reconcile unknown liability before retry"
        );
        let tasks = {
            let mut stmt=tx.prepare("SELECT body FROM course_tasks WHERE course_id=?1 AND revision=?2 ORDER BY task_key")?;
            let rows = stmt
                .query_map(params![id, revision], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows.iter()
                .map(|b| serde_json::from_str::<Task>(b))
                .collect::<serde_json::Result<Vec<_>>>()?
        };
        if let Some(key) = retry {
            ensure!(
                tasks.iter().any(|t| t.key == key
                    && t.approval_id == approval
                    && matches!(t.status, TaskStatus::Failed | TaskStatus::Interrupted)),
                "retry task is not stopped or owned"
            );
        }
        // An explicitly retried lesson may repair a rejected support check.
        // Preserve that exact report and restart only its stopped dependent.
        let repair = retry.and_then(|selected| {
            approved
                .plan
                .get("lessons")?
                .as_array()?
                .iter()
                .find_map(|lesson| {
                    let id = lesson.get("id")?.as_str()?;
                    let lesson_key = crate::courses::engine::lesson_task_key(id);
                    if selected != lesson_key.as_str() {
                        return None;
                    }
                    let support_key = crate::courses::engine::support_task_key(id);
                    let support = tasks.iter().find(|task| {
                        task.key == support_key
                            && task.approval_id == approval
                            && task.status == TaskStatus::Failed
                    })?;
                    let result = support.result.as_ref()?;
                    if result.get("reason")?.as_str()? != "unsupported content" {
                        return None;
                    }
                    Some((
                        lesson_key,
                        support_key,
                        result.get("support_report")?.clone(),
                    ))
                })
        });
        if let Some((_, _, report)) = &repair {
            let reference: crate::courses::engine::ArtifactRef =
                serde_json::from_value(report.clone())?;
            reference.validate()?;
            ensure!(reference.bytes <= 256 * 1024, "repair report exceeds bound");
        }
        for mut t in tasks.into_iter().filter(|t| t.approval_id == approval) {
            if t.status == TaskStatus::Completed {
                continue;
            }
            ensure!(
                matches!(t.status, TaskStatus::Failed | TaskStatus::Interrupted),
                "existing task is still running"
            );
            // Replay only the paid prerequisite of the explicitly retried support task.
            // Keep its attempt: production_call validates the artifact and lesson before
            // invoking support, and cannot fall through to a second paid dispatch.
            let replay = t.status == TaskStatus::Interrupted
                && t.kind == TaskKind::Text
                && t.checkpoint_attempt == Some(t.attempt)
                && approved
                    .plan
                    .get("lessons")
                    .and_then(Value::as_array)
                    .is_some_and(|lessons| {
                        lessons
                            .iter()
                            .filter_map(|l| l.get("id").and_then(Value::as_str))
                            .any(|lesson| {
                                (t.key == crate::courses::engine::lesson_task_key(lesson)
                                    && retry
                                        == Some(
                                            crate::courses::engine::support_task_key(lesson)
                                                .as_str(),
                                        ))
                                    || (0..3).any(|index| {
                                        t.key
                                            == crate::courses::engine::compiler_task_key(
                                                lesson, index,
                                            )
                                    })
                            })
                    })
                && t.checkpoint
                    .as_ref()
                    .and_then(|v| v.get("receipt"))
                    .and_then(|v| {
                        serde_json::from_value::<crate::courses::engine::ArtifactRef>(v.clone())
                            .ok()
                    })
                    .is_some_and(|r| {
                        r.bytes > 0
                            && r.bytes <= 256 * 1024
                            && r.sha256.len() == 64
                            && r.sha256
                                .bytes()
                                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    })
                && costs.iter().any(|e| {
                    e.task_key == t.key
                        && e.approval_id == approval
                        && e.revision == revision
                        && e.attempt == t.attempt
                        && e.state == CostState::Known
                        && e.actual_micros.is_some()
                        && e.request_id
                            == format!(
                                "{:x}",
                                Sha256::digest(
                                    format!("{}:{}:{}", approval, t.key, t.attempt).as_bytes()
                                )
                            )
                });
            if replay {
                t.status = TaskStatus::Running;
                t.result = None;
                write_task(&tx, &t)?;
                continue;
            }
            let dependent_repair = repair
                .as_ref()
                .is_some_and(|(_, dependent, _)| dependent == &t.key);
            if retry != Some(t.key.as_str()) && !dependent_repair {
                ensure!(
                    t.status == TaskStatus::Interrupted
                        && !costs.iter().any(|e| e.task_key == t.key
                            && e.approval_id == approval
                            && matches!(
                                e.state,
                                CostState::Known | CostState::Submitted | CostState::Unknown
                            )),
                    "explicit acknowledged task retry required"
                );
            } else {
                t.checkpoint = None;
                t.checkpoint_attempt = None;
            }
            t.attempt = t.attempt.checked_add(1).context("attempts exhausted")?;
            if let Some((lesson, _, report)) = &repair {
                if lesson == &t.key {
                    t.checkpoint = Some(serde_json::json!({"repair_support_report":report}));
                    t.checkpoint_attempt = Some(t.attempt);
                }
            }
            t.status = TaskStatus::Running;
            t.result = None;
            write_task(&tx, &t)?;
        }
        job.state = JobState::Running;
        job.sequence += 1;
        job.error = None;
        job.stage = "generation".into();
        write(&tx, &job)?;
        tx.commit()?;
        Ok(job)
    }
    pub fn workspace_output(&self, id: &str, revision: i64) -> Result<Option<CourseOutput>> {
        let conn = self.conn.lock();
        let body:Option<String>=conn.query_row("SELECT output FROM course_workspace_jobs WHERE course_id=?1 AND revision=?2 AND output IS NOT NULL ORDER BY rowid DESC LIMIT 1",params![id,revision],|r|r.get(0)).optional()?;
        body.map(|b| Ok(serde_json::from_str(&b)?)).transpose()
    }
    pub fn task_may_charge_again(&self, id: &str, key: &str) -> Result<bool> {
        Ok(budget::entries(&self.conn.lock(), id)?.iter().any(|c| {
            c.task_key == key
                && matches!(
                    c.state,
                    CostState::Known | CostState::Submitted | CostState::Unknown
                )
        }))
    }
}
