-- Separate analysis consent is never a production approval.
CREATE TABLE course_analysis_grants (
    id TEXT PRIMARY KEY,
    course_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision > 0),
    body TEXT NOT NULL CHECK (json_valid(body)),
    FOREIGN KEY (course_id, revision) REFERENCES course_revisions(course_id, revision)
);
-- Identical accounting projection to course_costs, but no production approval/task FK.
-- Analysis consent cannot create or mutate a production approval.
CREATE TABLE course_analysis_costs (
    request_id TEXT PRIMARY KEY,
    course_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    approval_id TEXT NOT NULL REFERENCES course_analysis_grants(id),
    task_key TEXT NOT NULL,
    attempt INTEGER NOT NULL CHECK(attempt > 0),
    currency TEXT NOT NULL,
    max_micros INTEGER NOT NULL CHECK(max_micros >= 0),
    actual_micros INTEGER CHECK(actual_micros >= 0),
    state TEXT NOT NULL CHECK(state IN ('held','submitted','known','unknown','released')),
    usage TEXT NOT NULL CHECK(json_valid(usage)),
    settled_revision INTEGER CHECK(settled_revision >= 0),
    UNIQUE(approval_id,task_key,attempt),
    FOREIGN KEY(course_id,revision) REFERENCES course_revisions(course_id,revision)
);
CREATE INDEX course_analysis_costs_course ON course_analysis_costs(course_id);
CREATE TABLE course_analysis_checkpoints (
    grant_id TEXT NOT NULL REFERENCES course_analysis_grants(id),
    task_key TEXT NOT NULL,
    body TEXT NOT NULL CHECK(json_valid(body)),
    PRIMARY KEY(grant_id,task_key)
);
CREATE TABLE course_analysis_results (
    grant_id TEXT PRIMARY KEY REFERENCES course_analysis_grants(id),
    course_id TEXT NOT NULL,
    source_fingerprint TEXT NOT NULL,
    body TEXT NOT NULL CHECK(json_valid(body))
);
CREATE TABLE course_production_pricing (
    approval_id TEXT PRIMARY KEY REFERENCES course_approvals(id),
    body TEXT NOT NULL CHECK(json_valid(body))
);
CREATE TABLE course_reading_progress (
    course_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision > 0),
    body TEXT NOT NULL CHECK (json_valid(body)),
    PRIMARY KEY (course_id, revision),
    FOREIGN KEY (course_id, revision) REFERENCES course_revisions(course_id, revision)
);
