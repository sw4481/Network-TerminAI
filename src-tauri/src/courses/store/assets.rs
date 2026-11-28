//! Transactional bindings to already published content-addressed assets.
use super::*;
use crate::courses::artifacts::MAX_ARTIFACT_BYTES;
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskAsset {
    pub name: String,
    pub sha256: String,
    pub bytes: u64,
}
#[derive(Debug, Clone)]
pub struct CompletedAssets {
    pub task: Task,
    pub assets: Vec<TaskAsset>,
}
pub(super) fn bindings(conn: &Connection, t: &Task) -> Result<Vec<TaskAsset>> {
    let mut statement = conn.prepare("SELECT asset_key,sha256,bytes FROM course_task_assets WHERE course_id=?1 AND revision=?2 AND task_key=?3 AND attempt=?4 ORDER BY asset_key")?;
    let rows = statement
        .query_map(params![t.course_id, t.revision, t.key, t.attempt], |r| {
            Ok(TaskAsset {
                name: r.get(0)?,
                sha256: r.get(1)?,
                bytes: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
fn validate(assets: &[TaskAsset]) -> Result<Vec<TaskAsset>> {
    ensure!(
        !assets.is_empty() && assets.len() <= 64,
        "task requires 1..64 assets"
    );
    let mut names = BTreeSet::new();
    for a in assets {
        ensure!(
            (1..=128).contains(&a.name.len())
                && a.name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                && names.insert(&a.name),
            "invalid or duplicate asset name"
        );
        ensure!(
            a.sha256.len() == 64
                && a.sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                && a.bytes <= MAX_ARTIFACT_BYTES,
            "invalid asset hash or size"
        );
    }
    let mut sorted = assets.to_vec();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(sorted)
}
impl CourseStore {
    pub fn complete_with_assets(
        &self,
        id: &str,
        approval_id: &str,
        key: &str,
        attempt: i32,
        assets: &[TaskAsset],
    ) -> Result<Task> {
        let assets = validate(assets)?;
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let c = course(&tx, id)?;
        active(&tx, &c, approval_id)?;
        let mut t = task(&tx, &c, key)?;
        ensure!(
            t.approval_id == approval_id && t.attempt == attempt,
            "stale task asset ownership"
        );
        if t.status == TaskStatus::Completed {
            ensure!(
                bindings(&tx, &t)? == assets,
                "conflicting completed asset replay"
            );
            return Ok(t);
        }
        ensure!(t.status == TaskStatus::Running, "task is not running");
        tx.execute(
            "DELETE FROM course_task_assets WHERE course_id=?1 AND revision=?2 AND task_key=?3",
            params![id, c.revision, key],
        )?;
        for a in &assets {
            tx.execute(
                "INSERT INTO course_task_assets VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![id, c.revision, key, a.name, attempt, a.sha256, a.bytes],
            )?;
        }
        t.status = TaskStatus::Completed;
        t.result = Some(serde_json::json!({"assets":assets}));
        write_task(&tx, &t)?;
        tx.commit()?;
        Ok(t)
    }
    pub(crate) fn finish_probe_attempt(&self, owned: &Task, failed: bool) -> Result<bool> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let body: Option<String> = tx
            .query_row(
                "SELECT body FROM course_tasks WHERE course_id=?1 AND revision=?2 AND task_key=?3",
                params![owned.course_id, owned.revision, owned.key],
                |r| r.get(0),
            )
            .optional()?;
        let Some(body) = body else { return Ok(false) };
        let mut t: Task = serde_json::from_str(&body)?;
        if t.status != TaskStatus::Running
            || t.approval_id != owned.approval_id
            || t.attempt != owned.attempt
            || t.kind != owned.kind
        {
            return Ok(false);
        }
        t.status = if failed {
            TaskStatus::Failed
        } else {
            TaskStatus::Interrupted
        };
        t.result =
            Some(serde_json::json!({"error":if failed{"probe_failed"}else{"probe_interrupted"}}));
        write_task(&tx, &t)?;
        tx.commit()?;
        Ok(true)
    }
    pub fn completed_binding_at(
        &self,
        id: &str,
        revision: i64,
        key: &str,
    ) -> Result<CompletedAssets> {
        let conn = self.conn.lock();
        let body: String = conn
            .query_row(
                "SELECT body FROM course_tasks WHERE course_id=?1 AND revision=?2 AND task_key=?3",
                params![id, revision, key],
                |r| r.get(0),
            )
            .optional()?
            .context("completed task not found in requested course revision")?;
        let task: Task = serde_json::from_str(&body)?;
        ensure!(
            task.status == TaskStatus::Completed
                && task.course_id == id
                && task.revision == revision
                && task.key == key,
            "task is not completed in requested course revision"
        );
        let assets = bindings(&conn, &task)?;
        ensure!(!assets.is_empty(), "completed task has no bound assets");
        Ok(CompletedAssets { task, assets })
    }
    pub fn get_task_assets(&self, id: &str, key: &str) -> Result<Vec<TaskAsset>> {
        let conn = self.conn.lock();
        let c = course(&conn, id)?;
        bindings(&conn, &task(&conn, &c, key)?)
    }
    pub(crate) fn current_completed_binding(&self, snapshot: &CompletedAssets) -> Result<Task> {
        let conn = self.conn.lock();
        let c = course(&conn, &snapshot.task.course_id)?;
        active(&conn, &c, &snapshot.task.approval_id)?;
        let t = task(&conn, &c, &snapshot.task.key)?;
        ensure!(
            t.status == TaskStatus::Completed
                && bounded(&t)? == bounded(&snapshot.task)?
                && bindings(&conn, &t)? == snapshot.assets,
            "completed asset binding changed during verification"
        );
        Ok(t)
    }
    pub fn completed_asset_bindings(&self) -> Result<Vec<CompletedAssets>> {
        let conn = self.conn.lock();
        let bodies = {
            let mut s=conn.prepare("SELECT t.body FROM course_tasks t JOIN courses c ON c.id=t.course_id AND c.revision=t.revision WHERE json_extract(t.body,'$.status')='completed' AND json_type(t.body,'$.result.assets')='array'")?;
            let rows = s
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        bodies
            .into_iter()
            .map(|body| {
                let t: Task = serde_json::from_str(&body)?;
                let assets = bindings(&conn, &t)?;
                Ok(CompletedAssets { task: t, assets })
            })
            .collect()
    }
    /// Conditional update only: filesystem verification happens before taking this DB lock.
    pub fn invalidate_task_assets(&self, snapshot: &CompletedAssets) -> Result<bool> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let c = course(&tx, &snapshot.task.course_id)?;
        if c.revision != snapshot.task.revision {
            return Ok(false);
        }
        let mut t = task(&tx, &c, &snapshot.task.key)?;
        if t.status != TaskStatus::Completed
            || bounded(&t)? != bounded(&snapshot.task)?
            || bindings(&tx, &t)? != snapshot.assets
        {
            return Ok(false);
        }
        t.status = TaskStatus::Interrupted;
        t.result = Some(serde_json::json!({"error":"saved_assets_invalid"}));
        write_task(&tx, &t)?;
        tx.commit()?;
        Ok(true)
    }
}
pub(super) fn copy_task_assets(
    tx: &Connection,
    id: &str,
    oldrev: i64,
    newrev: i64,
    key: &str,
) -> Result<()> {
    tx.execute("INSERT INTO course_task_assets SELECT course_id,?3,task_key,asset_key,attempt,sha256,bytes FROM course_task_assets WHERE course_id=?1 AND revision=?2 AND task_key=?4",params![id,oldrev,newrev,key])?;
    Ok(())
}
