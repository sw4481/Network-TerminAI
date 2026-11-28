CREATE TABLE course_costs (
    request_id TEXT PRIMARY KEY,
    course_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    approval_id TEXT NOT NULL,
    task_key TEXT NOT NULL,
    attempt INTEGER NOT NULL CHECK(attempt > 0),
    currency TEXT NOT NULL,
    max_micros INTEGER NOT NULL CHECK(max_micros >= 0),
    actual_micros INTEGER CHECK(actual_micros >= 0),
    state TEXT NOT NULL CHECK(state IN ('held','submitted','known','unknown','released')),
    usage TEXT NOT NULL,
    settled_revision INTEGER CHECK(settled_revision > 0),
    UNIQUE(course_id,revision,task_key,attempt),
    FOREIGN KEY(course_id,revision,task_key) REFERENCES course_tasks(course_id,revision,task_key),
    FOREIGN KEY(approval_id,course_id,revision) REFERENCES course_approvals(id,course_id,revision)
);
CREATE INDEX course_costs_course ON course_costs(course_id);
CREATE TABLE course_task_assets (
    course_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    task_key TEXT NOT NULL,
    asset_key TEXT NOT NULL CHECK(length(asset_key) BETWEEN 1 AND 128 AND asset_key NOT GLOB '*[^A-Za-z0-9_-]*'),
    attempt INTEGER NOT NULL CHECK(attempt > 0),
    sha256 TEXT NOT NULL CHECK(length(sha256)=64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
    bytes INTEGER NOT NULL CHECK(bytes BETWEEN 0 AND 268435456),
    PRIMARY KEY(course_id,revision,task_key,asset_key),
    FOREIGN KEY(course_id,revision,task_key) REFERENCES course_tasks(course_id,revision,task_key)
);
