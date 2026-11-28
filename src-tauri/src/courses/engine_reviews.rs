//! Operator review is independent of native generation and reading progress.
use super::*;
use crate::courses::store::{LessonReview, ReviewRequest};
impl CourseEngine<'_> {
    pub fn lesson_review_save(&self, request: &ReviewRequest) -> Result<LessonReview> {
        // Share the existing generation/export slot: a review cannot change an
        // export's accepted snapshot or race a generation replacing its inputs.
        let _slot =
            self.runtime.active_job.try_lock().map_err(|_| {
                anyhow::anyhow!("finish the active course operation before reviewing")
            })?;
        let target = &request.target;
        let view = self.lesson_get(&target.course_id, target.revision, &target.lesson_id)?;
        ensure!(
            view.review_target.as_ref() == Some(target),
            "review content changed; reload the lesson"
        );
        self.runtime.store.save_lesson_review(request)
    }
}
