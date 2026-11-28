-- Workspace orchestration records contain no source paths, prompts or provider credentials.
CREATE TABLE course_workspace_jobs (
    id TEXT PRIMARY KEY,
    course_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision > 0),
    state TEXT NOT NULL CHECK(state IN ('running','cancelling','cancelled','interrupted','failed','needs_review','completed')),
    body TEXT NOT NULL CHECK(json_valid(body)),
    action TEXT NOT NULL CHECK(json_valid(action)),
    output TEXT CHECK(output IS NULL OR json_valid(output)),
    FOREIGN KEY(course_id,revision) REFERENCES course_revisions(course_id,revision)
);
CREATE INDEX course_workspace_jobs_course ON course_workspace_jobs(course_id);
-- One live coordinator across the runtime, even before its asynchronous task starts.
CREATE UNIQUE INDEX course_workspace_jobs_active ON course_workspace_jobs((1)) WHERE state IN ('running','cancelling');
