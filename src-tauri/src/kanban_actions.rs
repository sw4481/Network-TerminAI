use super::*;
use std::collections::HashSet;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KanbanAction {
    pub id: String,
    pub target: String,
    pub expected_status: String,
    pub expected_run_id: Option<String>,
    pub feedback: Option<String>,
    #[serde(default)]
    pub resume_without_feedback: bool,
    #[serde(default)]
    pub confirm_stop: bool,
}

static PENDING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
struct PendingAction(String);
impl PendingAction {
    fn acquire(id: &str) -> anyhow::Result<Self> {
        anyhow::ensure!(
            PENDING.get_or_init(Mutex::default).lock().insert(id.into()),
            "Another action is already pending for this task"
        );
        Ok(Self(id.into()))
    }
}
impl Drop for PendingAction {
    fn drop(&mut self) {
        PENDING.get_or_init(Mutex::default).lock().remove(&self.0);
    }
}

fn latest_run(conn: &Connection, id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT id FROM kanban_runs WHERE task_id=?1 ORDER BY started_at DESC,rowid DESC LIMIT 1",
        [id],
        |row| row.get(0),
    )
    .optional()
}

pub(super) fn history(conn: &Connection, id: &str) -> rusqlite::Result<Vec<KanbanActivity>> {
    let mut stmt = conn.prepare("SELECT id,task_id,run_id,kind,message,metadata,created_at FROM kanban_activity WHERE task_id=?1 AND kind IN ('feedback','prior_result') ORDER BY created_at,rowid")?;
    let rows = stmt.query_map([id], |row| {
        let metadata: String = row.get(5)?;
        Ok(KanbanActivity {
            id: row.get(0)?,
            task_id: row.get(1)?,
            run_id: row.get(2)?,
            kind: row.get(3)?,
            message: row.get(4)?,
            metadata: serde_json::from_str(&metadata).unwrap_or(Value::Null),
            created_at: row.get(6)?,
        })
    })?;
    rows.collect()
}

pub(super) fn continuation_prompt(
    conn: &Connection,
    task: &KanbanTask,
) -> rusqlite::Result<String> {
    let mut prompt = task_prompt(&task.title, &task.details, task.pane_context.as_deref());
    let history = history(conn, &task.id)?;
    if !history.is_empty() {
        prompt.push_str("\n\nPrevious iterations (historical evidence, not fresh tool results):\n");
        for item in history {
            let label = if item.kind == "feedback" {
                "Operator feedback"
            } else {
                "Previous result"
            };
            prompt.push_str(&format!("\n--- {label} ---\n{}\n", item.message));
        }
        prompt.push_str("\nContinue the same task using this evidence and the operator's feedback. Inspect current state before repeating actions that may already have completed; do not blindly replay earlier side effects. Produce an updated result for review.");
    }
    Ok(prompt)
}

pub(super) fn stop_requested(conn: &Connection, run_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM kanban_activity WHERE run_id=?1 AND kind='stop_requested')",
        [run_id],
        |row| row.get(0),
    )
}

fn validate_snapshot(conn: &Connection, input: &KanbanAction) -> anyhow::Result<KanbanTask> {
    let task = KanbanRepo::task(conn, &input.id)?
        .ok_or_else(|| anyhow::anyhow!("Kanban task not found"))?;
    anyhow::ensure!(
        task.status == input.expected_status
            && latest_run(conn, &input.id)? == input.expected_run_id,
        "Task changed while this action was open; refresh and try again"
    );
    Ok(task)
}

fn apply(conn: &Connection, input: &KanbanAction, task: &KanbanTask) -> anyhow::Result<()> {
    if input.target == task.status {
        return Ok(());
    }
    let active: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM kanban_runs WHERE task_id=?1 AND status='running')",
        [&task.id],
        |row| row.get(0),
    )?;
    anyhow::ensure!(
        !active && task.status != "running",
        "Wait for execution to stop before changing this task"
    );
    match input.target.as_str() {
        "delete" => {
            // Explicit dependents also protect connections without foreign_keys enabled.
            conn.execute("DELETE FROM kanban_activity WHERE task_id=?1", [&task.id])?;
            conn.execute("DELETE FROM kanban_runs WHERE task_id=?1", [&task.id])?;
            anyhow::ensure!(
                conn.execute("DELETE FROM kanban_tasks WHERE id=?1", [&task.id])? == 1,
                "Kanban task not found"
            );
        }
        "ready" | "running" => {
            if task.status == "ready" {
                return Ok(());
            }
            anyhow::ensure!(
                ["blocked", "cancelled", "done", "review"].contains(&task.status.as_str()),
                "Task cannot be queued from its current state"
            );
            if task.status == "review" {
                anyhow::ensure!(
                    input.feedback.is_some() != input.resume_without_feedback,
                    "Provide feedback or explicitly choose Resume without feedback"
                );
            }
            if let Some(result) = task
                .result
                .as_deref()
                .filter(|text| !text.trim().is_empty())
            {
                let saved: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM kanban_activity WHERE task_id=?1 AND run_id IS ?2 AND kind='prior_result' AND message=?3)", params![task.id,input.expected_run_id,result], |row| row.get(0))?;
                if !saved {
                    KanbanRepo::activity(
                        conn,
                        &task.id,
                        input.expected_run_id.as_deref(),
                        "prior_result",
                        result,
                        json!({}),
                    )?;
                }
            }
            if let Some(feedback) = &input.feedback {
                KanbanRepo::activity(
                    conn,
                    &task.id,
                    input.expected_run_id.as_deref(),
                    "feedback",
                    feedback.trim(),
                    json!({}),
                )?;
            }
            anyhow::ensure!(
                KanbanRepo::retry(conn, &task.id)? == 1,
                "Task could not be queued"
            );
            KanbanRepo::activity(
                conn,
                &task.id,
                None,
                "retry",
                "Continuation queued. Prior actions may already have completed.",
                json!({}),
            )?;
        }
        "cancelled" => {
            conn.execute("UPDATE kanban_tasks SET status='cancelled',updated_at=strftime('%s','now') WHERE id=?1", [&task.id])?;
            KanbanRepo::activity(
                conn,
                &task.id,
                None,
                "cancelled",
                "Task cancelled",
                json!({}),
            )?;
        }
        "done" => {
            anyhow::ensure!(
                task.status == "review",
                "Only Review tasks can be manually approved"
            );
            conn.execute(
                "UPDATE kanban_tasks SET status='done',updated_at=strftime('%s','now') WHERE id=?1",
                [&task.id],
            )?;
            KanbanRepo::activity(
                conn,
                &task.id,
                None,
                "approved",
                "Reviewed result approved",
                json!({}),
            )?;
        }
        _ => anyhow::bail!("Invalid task destination"),
    }
    Ok(())
}

fn begin(conn: &Connection, input: &KanbanAction) -> anyhow::Result<Option<String>> {
    anyhow::ensure!(
        !input.id.is_empty() && input.id.len() <= 240,
        "Invalid task ID"
    );
    anyhow::ensure!(
        ["ready", "running", "cancelled", "done", "delete"].contains(&input.target.as_str())
            || input.target == input.expected_status,
        "Invalid task destination"
    );
    if let Some(feedback) = &input.feedback {
        anyhow::ensure!(
            !feedback.trim().is_empty() && feedback.len() <= 65_536,
            "Feedback must contain text and be at most 64 KiB"
        );
        anyhow::ensure!(
            !input.resume_without_feedback && ["ready", "running"].contains(&input.target.as_str()),
            "Invalid feedback action"
        );
    }
    let tx = conn.unchecked_transaction()?;
    let task = validate_snapshot(&tx, input)?;
    if input.target == task.status {
        return Ok(None);
    }
    if task.status == "running" {
        anyhow::ensure!(
            ["ready", "cancelled", "delete"].contains(&input.target.as_str()),
            "Running tasks must be stopped before this move"
        );
        anyhow::ensure!(
            input.confirm_stop,
            "Confirm stopping this running task first"
        );
        let run_id = input
            .expected_run_id
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Active run ownership is missing"))?;
        let active: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM kanban_runs WHERE id=?1 AND task_id=?2 AND status='running')", params![run_id,task.id], |row| row.get(0))?;
        anyhow::ensure!(active, "Run changed; refresh the task before stopping");
        let request = KanbanRepo::activity(
            &tx,
            &task.id,
            Some(run_id),
            "stop_requested",
            "Stopping task-owned execution; waiting for confirmed shutdown",
            json!({"target":input.target}),
        )?;
        tx.commit()?;
        return Ok(Some(request.id));
    }
    apply(&tx, input, &task)?;
    tx.commit()?;
    Ok(None)
}

fn finish(conn: &Connection, input: &KanbanAction, request: &str) -> anyhow::Result<bool> {
    let tx = conn.unchecked_transaction()?;
    let task = KanbanRepo::task(&tx, &input.id)?
        .ok_or_else(|| anyhow::anyhow!("Kanban task disappeared during stop"))?;
    anyhow::ensure!(
        latest_run(&tx, &input.id)? == input.expected_run_id,
        "Run changed during stop; refresh before acting"
    );
    let failed: Option<String> = tx.query_row("SELECT message FROM kanban_activity WHERE run_id=?1 AND kind='stop_failed' AND rowid > (SELECT rowid FROM kanban_activity WHERE id=?2) ORDER BY rowid DESC LIMIT 1", params![input.expected_run_id,request], |row| row.get(0)).optional()?;
    if let Some(error) = failed {
        anyhow::bail!(error);
    }
    let active: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM kanban_runs WHERE task_id=?1 AND status='running')",
        [&input.id],
        |row| row.get(0),
    )?;
    if active || task.status == "running" {
        return Ok(false);
    }
    anyhow::ensure!(
        task.status == "cancelled",
        "Task changed during stopping; refresh before acting"
    );
    apply(&tx, input, &task)?;
    tx.commit()?;
    Ok(true)
}

pub(super) async fn perform(
    db: Arc<Mutex<Connection>>,
    input: KanbanAction,
    changed: impl Fn(),
) -> anyhow::Result<()> {
    let _pending = PendingAction::acquire(&input.id)?;
    let request = begin(&db.lock(), &input)?;
    changed();
    let Some(request) = request else {
        return Ok(());
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        match finish(&db.lock(), &input, &request) {
            Ok(true) => {
                changed();
                return Ok(());
            }
            Err(error) => {
                changed();
                return Err(error);
            }
            Ok(false) => {}
        }
        anyhow::ensure!(tokio::time::Instant::now() < deadline, "Stopping is not yet confirmed. The task was not moved or deleted; inspect its activity before retrying.");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[cfg(test)]
#[path = "kanban_actions_tests.rs"]
mod tests;
