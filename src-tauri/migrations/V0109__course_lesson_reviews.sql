CREATE TABLE course_lesson_reviews (
    id TEXT PRIMARY KEY,
    course_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    approval_id TEXT NOT NULL REFERENCES course_approvals(id),
    lesson_id TEXT NOT NULL,
    lesson_sha256 TEXT NOT NULL CHECK(length(lesson_sha256)=64),
    validation_sha256 TEXT NOT NULL CHECK(length(validation_sha256)=64),
    source_content_sha256 TEXT NOT NULL CHECK(length(source_content_sha256)=64),
    decision TEXT NOT NULL CHECK(decision IN ('accepted','needs_correction')),
    note TEXT NOT NULL,
    reviewer TEXT NOT NULL CHECK(reviewer='local_operator'),
    created_at TEXT NOT NULL,
    FOREIGN KEY(course_id,revision) REFERENCES course_revisions(course_id,revision)
);
CREATE INDEX course_lesson_reviews_latest ON course_lesson_reviews(course_id,revision,lesson_id);
CREATE TRIGGER course_lesson_reviews_no_update BEFORE UPDATE ON course_lesson_reviews
BEGIN SELECT RAISE(ABORT,'Course lesson reviews are append-only'); END;
CREATE TRIGGER course_lesson_reviews_no_delete BEFORE DELETE ON course_lesson_reviews
BEGIN SELECT RAISE(ABORT,'Course lesson reviews are append-only'); END;
