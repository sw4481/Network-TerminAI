CREATE TABLE courses (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision > 0),
    active_approval_id TEXT REFERENCES course_approvals(id)
);
CREATE TABLE course_revisions (
    course_id TEXT NOT NULL REFERENCES courses(id),
    revision INTEGER NOT NULL CHECK(revision > 0),
    body TEXT NOT NULL,
    PRIMARY KEY(course_id, revision)
);
CREATE TABLE course_approvals (
    id TEXT PRIMARY KEY,
    course_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    body TEXT NOT NULL,
    FOREIGN KEY(course_id, revision) REFERENCES course_revisions(course_id, revision),
    UNIQUE(id, course_id, revision)
);
CREATE TABLE course_tasks (
    course_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    task_key TEXT NOT NULL,
    approval_id TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY(course_id, revision, task_key),
    FOREIGN KEY(approval_id, course_id, revision) REFERENCES course_approvals(id, course_id, revision)
);
