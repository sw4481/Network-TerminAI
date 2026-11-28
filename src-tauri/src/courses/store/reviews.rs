//! Explicit operator source reviews. Original generated artifacts are never rewritten.
use super::*;
use crate::courses::engine::lesson_task_key;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewTarget {
    pub course_id: String,
    pub revision: i64,
    pub approval_id: String,
    pub lesson_id: String,
    pub lesson_sha256: String,
    pub validation_sha256: String,
    pub source_content_sha256: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDecision {
    Accepted,
    NeedsCorrection,
}
impl ReviewDecision {
    fn name(&self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::NeedsCorrection => "needs_correction",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LessonReview {
    pub id: String,
    pub target: ReviewTarget,
    pub decision: ReviewDecision,
    pub note: String,
    pub reviewer: String,
    pub created_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewRequest {
    pub target: ReviewTarget,
    pub expected_review_id: Option<String>,
    pub decision: ReviewDecision,
    pub note: String,
    pub acknowledge_source_review: bool,
}
const SELECT: &str="SELECT id,course_id,revision,approval_id,lesson_id,lesson_sha256,validation_sha256,source_content_sha256,decision,note,reviewer,created_at FROM course_lesson_reviews WHERE course_id=?1 AND revision=?2 AND lesson_id=?3 ORDER BY rowid DESC";
fn decode(row: &rusqlite::Row<'_>) -> rusqlite::Result<LessonReview> {
    let decision: String = row.get(8)?;
    let decision = match decision.as_str() {
        "accepted" => ReviewDecision::Accepted,
        "needs_correction" => ReviewDecision::NeedsCorrection,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(LessonReview {
        id: row.get(0)?,
        target: ReviewTarget {
            course_id: row.get(1)?,
            revision: row.get(2)?,
            approval_id: row.get(3)?,
            lesson_id: row.get(4)?,
            lesson_sha256: row.get(5)?,
            validation_sha256: row.get(6)?,
            source_content_sha256: row.get(7)?,
        },
        decision,
        note: row.get(9)?,
        reviewer: row.get(10)?,
        created_at: row.get(11)?,
    })
}
fn latest(conn: &Connection, target: &ReviewTarget) -> Result<Option<LessonReview>> {
    Ok(conn
        .query_row(
            &format!("{SELECT} LIMIT 1"),
            params![target.course_id, target.revision, target.lesson_id],
            decode,
        )
        .optional()?)
}
fn verify_target(conn: &Connection, target: &ReviewTarget) -> Result<()> {
    let c = course(conn, &target.course_id)?;
    ensure!(
        c.revision == target.revision,
        "stale review revision; reload the lesson"
    );
    let a = active(conn, &c, &target.approval_id)?;
    ensure!(
        a.source_content_sha256.as_deref() == Some(target.source_content_sha256.as_str())
            && learning::content_fingerprint(conn, &c.id, c.revision)?
                == target.source_content_sha256,
        "review source content changed"
    );
    let plan: crate::courses::engine::Syllabus = serde_json::from_value(a.plan)?;
    ensure!(
        plan.lessons.iter().any(|p| p.id == target.lesson_id),
        "review lesson not in approval"
    );
    let task = task(conn, &c, &lesson_task_key(&target.lesson_id))?;
    ensure!(
        task.status == TaskStatus::Completed && task.approval_id == target.approval_id,
        "review requires a completed current lesson"
    );
    let bound = assets::bindings(conn, &task)?;
    ensure!(
        bound
            .iter()
            .any(|b| b.name == "lesson" && b.sha256 == target.lesson_sha256)
            && bound
                .iter()
                .any(|b| b.name == "validation" && b.sha256 == target.validation_sha256),
        "review lesson or validation changed"
    );
    Ok(())
}
impl CourseStore {
    pub fn lesson_review_version(&self, id: &str, revision: i64) -> Result<i64> {
        Ok(self.conn.lock().query_row("SELECT COALESCE(MAX(rowid),0) FROM course_lesson_reviews WHERE course_id=?1 AND revision=?2",params![id,revision],|r|r.get(0))?)
    }
    pub fn lesson_review(&self, target: &ReviewTarget) -> Result<Option<LessonReview>> {
        let conn = self.conn.lock();
        let result = latest(&conn, target)?;
        Ok(result.filter(|review| review.target == *target))
    }
    pub fn lesson_review_history(
        &self,
        id: &str,
        revision: i64,
        lesson: &str,
    ) -> Result<Vec<LessonReview>> {
        let conn = self.conn.lock();
        let mut statement = conn.prepare(&format!("{SELECT} LIMIT 100"))?;
        let records = statement
            .query_map(params![id, revision, lesson], decode)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(records)
    }
    pub(crate) fn save_lesson_review(&self, request: &ReviewRequest) -> Result<LessonReview> {
        ensure!(
            request.acknowledge_source_review,
            "explicit source-review acknowledgement required"
        );
        let note = request.note.trim();
        ensure!(
            note.len() <= 2048
                && !note
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\t')),
            "invalid review note"
        );
        ensure!(
            request.decision != ReviewDecision::NeedsCorrection || !note.is_empty(),
            "describe the correction required"
        );
        bounded(request)?;
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        verify_target(&tx, &request.target)?;
        let previous =
            latest(&tx, &request.target)?.filter(|review| review.target == request.target);
        if let Some(previous) = &previous {
            if previous.target == request.target
                && previous.decision == request.decision
                && previous.note == note
            {
                return Ok(previous.clone());
            }
        }
        ensure!(
            previous.as_ref().map(|r| r.id.as_str()) == request.expected_review_id.as_deref(),
            "review changed; reload the lesson before deciding"
        );
        let record = LessonReview {
            id: Uuid::new_v4().to_string(),
            target: request.target.clone(),
            decision: request.decision.clone(),
            note: note.into(),
            reviewer: "local_operator".into(),
            created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        };
        let t = &record.target;
        tx.execute(
            "INSERT INTO course_lesson_reviews VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                record.id,
                t.course_id,
                t.revision,
                t.approval_id,
                t.lesson_id,
                t.lesson_sha256,
                t.validation_sha256,
                t.source_content_sha256,
                record.decision.name(),
                record.note,
                record.reviewer,
                record.created_at
            ],
        )?;
        tx.commit()?;
        Ok(record)
    }
}
