CREATE TABLE course_sources (
    id TEXT PRIMARY KEY,
    identity TEXT NOT NULL UNIQUE,
    body TEXT NOT NULL
);
CREATE TABLE course_sections (
    source_id TEXT NOT NULL REFERENCES course_sources(id),
    ordinal INTEGER NOT NULL CHECK(ordinal >= 0),
    body TEXT NOT NULL,
    PRIMARY KEY(source_id, ordinal)
);
CREATE TABLE course_revision_sources (
    course_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    source_id TEXT NOT NULL REFERENCES course_sources(id),
    PRIMARY KEY(course_id, revision, source_id),
    FOREIGN KEY(course_id, revision) REFERENCES course_revisions(course_id, revision)
);
CREATE INDEX course_revision_sources_source ON course_revision_sources(source_id);
