-- T02.3a: native metadata only. Protected bodies remain encrypted artifacts.
-- FK-enabled connection required. No automatic cascade, GC, approval or resume.
CREATE TABLE fw_migration_projects (
    id TEXT PRIMARY KEY NOT NULL CHECK(length(id) BETWEEN 1 AND 128 AND id NOT GLOB '*[^A-Za-z0-9_-]*'),
    envelope_id TEXT NOT NULL REFERENCES vault_envelopes(id) ON DELETE RESTRICT,
    key_version INTEGER NOT NULL CHECK(key_version BETWEEN 1 AND 2147483647),
    state TEXT NOT NULL DEFAULT 'active' CHECK(state IN ('active','pending_delete')),
    revision_no INTEGER NOT NULL DEFAULT 0 CHECK(revision_no BETWEEN 0 AND 2147483647),
    current_revision_id TEXT,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    UNIQUE(id,envelope_id,key_version),
    FOREIGN KEY(id,current_revision_id) REFERENCES fw_migration_history(project_id,id) ON DELETE RESTRICT
);
CREATE INDEX fw_migration_projects_envelope ON fw_migration_projects(envelope_id);

CREATE TABLE fw_migration_owners (
    id TEXT PRIMARY KEY NOT NULL CHECK(length(id) BETWEEN 1 AND 128 AND id NOT GLOB '*[^A-Za-z0-9_-]*'),
    project_id TEXT NOT NULL REFERENCES fw_migration_projects(id) ON DELETE RESTRICT,
    kind TEXT NOT NULL CHECK(kind IN ('snapshot','revision','run')),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    UNIQUE(project_id,id,kind)
);

CREATE TABLE fw_migration_artifacts (
    id TEXT PRIMARY KEY NOT NULL CHECK(length(id) BETWEEN 1 AND 128 AND id NOT GLOB '*[^A-Za-z0-9_-]*'),
    project_id TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    owner_kind TEXT NOT NULL CHECK(owner_kind IN ('snapshot','revision','run')),
    job_attempt INTEGER,
    job_generation INTEGER,
    format TEXT NOT NULL CHECK(length(format) BETWEEN 1 AND 64),
    format_version INTEGER NOT NULL CHECK(format_version=1),
    envelope_id TEXT NOT NULL,
    key_version INTEGER NOT NULL CHECK(key_version BETWEEN 1 AND 2147483647),
    plaintext_bytes INTEGER NOT NULL CHECK(plaintext_bytes BETWEEN 0 AND 268435412),
    plaintext_sha256 TEXT NOT NULL CHECK(length(plaintext_sha256)=64 AND plaintext_sha256 NOT GLOB '*[^0-9a-f]*'),
    cipher_sha256 TEXT CHECK(length(cipher_sha256)=64 AND cipher_sha256 NOT GLOB '*[^0-9a-f]*'),
    cipher_bytes INTEGER,
    state TEXT NOT NULL DEFAULT 'reserved' CHECK(state IN ('reserved','published','finished')),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    UNIQUE(project_id,id),
    FOREIGN KEY(project_id,owner_id,owner_kind) REFERENCES fw_migration_owners(project_id,id,kind) ON DELETE RESTRICT,
    FOREIGN KEY(project_id,envelope_id,key_version) REFERENCES fw_migration_projects(id,envelope_id,key_version) ON DELETE RESTRICT,
    FOREIGN KEY(project_id,owner_id,job_attempt,job_generation) REFERENCES fw_migration_jobs(project_id,run_id,attempt,generation) ON DELETE RESTRICT,
    CHECK((owner_kind='run' AND job_attempt IS NOT NULL AND job_generation IS NOT NULL) OR (owner_kind!='run' AND job_attempt IS NULL AND job_generation IS NULL)),
    CHECK((state='reserved' AND cipher_sha256 IS NULL AND cipher_bytes IS NULL)
       OR (state IN ('published','finished') AND cipher_sha256 IS NOT NULL AND cipher_bytes IS NOT NULL AND cipher_bytes=plaintext_bytes+44))
);
CREATE INDEX fw_migration_artifacts_recovery ON fw_migration_artifacts(project_id,state,id);

-- One immutable table for protected snapshot/revision/manifest/approval references.
CREATE TABLE fw_migration_history (
    id TEXT PRIMARY KEY NOT NULL CHECK(length(id) BETWEEN 1 AND 128 AND id NOT GLOB '*[^A-Za-z0-9_-]*'),
    project_id TEXT NOT NULL REFERENCES fw_migration_projects(id) ON DELETE RESTRICT,
    kind TEXT NOT NULL CHECK(kind IN ('snapshot','revision','manifest','approval')),
    artifact_id TEXT NOT NULL,
    content_sha256 TEXT NOT NULL CHECK(length(content_sha256)=64 AND content_sha256 NOT GLOB '*[^0-9a-f]*'),
    subject_id TEXT,
    subject_sha256 TEXT CHECK(length(subject_sha256)=64 AND subject_sha256 NOT GLOB '*[^0-9a-f]*'),
    parent_id TEXT,
    action TEXT CHECK(action IN ('review_conversion','stage','prepare_target','assign','deploy','cleanup')),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    UNIQUE(project_id,id),
    FOREIGN KEY(project_id,artifact_id) REFERENCES fw_migration_artifacts(project_id,id) ON DELETE RESTRICT,
    FOREIGN KEY(project_id,subject_id) REFERENCES fw_migration_history(project_id,id) ON DELETE RESTRICT,
    FOREIGN KEY(project_id,parent_id) REFERENCES fw_migration_history(project_id,id) ON DELETE RESTRICT,
    CHECK((kind='snapshot' AND subject_id IS NULL AND subject_sha256 IS NULL AND parent_id IS NULL AND action IS NULL)
       OR (kind='revision' AND subject_id IS NOT NULL AND subject_sha256 IS NOT NULL AND action IS NULL)
       OR (kind='manifest' AND subject_id IS NOT NULL AND subject_sha256 IS NOT NULL AND parent_id IS NULL AND action IS NULL)
       OR (kind='approval' AND subject_id IS NOT NULL AND subject_sha256 IS NOT NULL AND parent_id IS NULL AND action IS NOT NULL))
);

CREATE TABLE fw_migration_jobs (
    project_id TEXT NOT NULL REFERENCES fw_migration_projects(id) ON DELETE RESTRICT,
    run_id TEXT NOT NULL,
    owner_kind TEXT NOT NULL DEFAULT 'run' CHECK(owner_kind='run'),
    attempt INTEGER NOT NULL CHECK(attempt BETWEEN 1 AND 2147483647),
    generation INTEGER NOT NULL CHECK(generation BETWEEN 1 AND 2147483647),
    revision_id TEXT NOT NULL,
    sequence INTEGER NOT NULL DEFAULT 0 CHECK(sequence BETWEEN 0 AND 2147483647),
    state TEXT NOT NULL DEFAULT 'running' CHECK(state IN ('running','uncertain','finished','cancelled')),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY(project_id,run_id,attempt),
    UNIQUE(project_id,run_id,attempt,generation),
    FOREIGN KEY(project_id,run_id,owner_kind) REFERENCES fw_migration_owners(project_id,id,kind) ON DELETE RESTRICT,
    FOREIGN KEY(project_id,revision_id) REFERENCES fw_migration_history(project_id,id) ON DELETE RESTRICT
);
CREATE INDEX fw_migration_jobs_recovery ON fw_migration_jobs(project_id,state);

CREATE TABLE fw_migration_checkpoints (
    project_id TEXT NOT NULL,
    run_id TEXT NOT NULL,
    attempt INTEGER NOT NULL,
    generation INTEGER NOT NULL,
    sequence INTEGER NOT NULL CHECK(sequence BETWEEN 1 AND 2147483647),
    artifact_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('running','uncertain','finished','cancelled')),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY(project_id,run_id,attempt,sequence),
    UNIQUE(artifact_id),
    FOREIGN KEY(project_id,run_id,attempt,generation) REFERENCES fw_migration_jobs(project_id,run_id,attempt,generation) ON DELETE RESTRICT,
    FOREIGN KEY(project_id,artifact_id) REFERENCES fw_migration_artifacts(project_id,id) ON DELETE RESTRICT
);

CREATE TRIGGER fw_migration_project_identity BEFORE UPDATE ON fw_migration_projects
WHEN NEW.id IS NOT OLD.id OR NEW.envelope_id IS NOT OLD.envelope_id OR NEW.key_version IS NOT OLD.key_version OR NEW.created_at IS NOT OLD.created_at
BEGIN SELECT RAISE(ABORT,'FW_STATE_IMMUTABLE'); END;
CREATE TRIGGER fw_migration_owner_update BEFORE UPDATE ON fw_migration_owners
BEGIN SELECT RAISE(ABORT,'FW_STATE_IMMUTABLE'); END;
CREATE TRIGGER fw_migration_owner_delete BEFORE DELETE ON fw_migration_owners
BEGIN SELECT RAISE(ABORT,'FW_STATE_IMMUTABLE'); END;
CREATE TRIGGER fw_migration_artifact_update BEFORE UPDATE ON fw_migration_artifacts
WHEN NEW.id IS NOT OLD.id OR NEW.project_id IS NOT OLD.project_id OR NEW.owner_id IS NOT OLD.owner_id OR NEW.owner_kind IS NOT OLD.owner_kind
 OR NEW.job_attempt IS NOT OLD.job_attempt OR NEW.job_generation IS NOT OLD.job_generation
 OR NEW.format IS NOT OLD.format OR NEW.format_version IS NOT OLD.format_version OR NEW.envelope_id IS NOT OLD.envelope_id OR NEW.key_version IS NOT OLD.key_version
 OR NEW.plaintext_bytes IS NOT OLD.plaintext_bytes OR NEW.plaintext_sha256 IS NOT OLD.plaintext_sha256 OR NEW.created_at IS NOT OLD.created_at
 OR NOT ((OLD.state='reserved' AND NEW.state='published') OR (OLD.state='published' AND NEW.state='finished' AND NEW.cipher_sha256 IS OLD.cipher_sha256 AND NEW.cipher_bytes IS OLD.cipher_bytes))
BEGIN SELECT RAISE(ABORT,'FW_STATE_IMMUTABLE'); END;
CREATE TRIGGER fw_migration_artifact_delete BEFORE DELETE ON fw_migration_artifacts
BEGIN SELECT RAISE(ABORT,'FW_STATE_IMMUTABLE'); END;
CREATE TRIGGER fw_migration_history_update BEFORE UPDATE ON fw_migration_history
BEGIN SELECT RAISE(ABORT,'FW_STATE_IMMUTABLE'); END;
CREATE TRIGGER fw_migration_history_delete BEFORE DELETE ON fw_migration_history
BEGIN SELECT RAISE(ABORT,'FW_STATE_IMMUTABLE'); END;
CREATE TRIGGER fw_migration_job_update BEFORE UPDATE ON fw_migration_jobs
WHEN NEW.project_id IS NOT OLD.project_id OR NEW.run_id IS NOT OLD.run_id OR NEW.owner_kind IS NOT OLD.owner_kind OR NEW.attempt IS NOT OLD.attempt
 OR NEW.generation IS NOT OLD.generation OR NEW.revision_id IS NOT OLD.revision_id OR NEW.created_at IS NOT OLD.created_at OR NEW.sequence!=OLD.sequence+1
 OR NOT (OLD.state='running' OR (OLD.state='uncertain' AND NEW.state='uncertain'))
BEGIN SELECT RAISE(ABORT,'FW_STATE_TRANSITION'); END;
CREATE TRIGGER fw_migration_job_delete BEFORE DELETE ON fw_migration_jobs
BEGIN SELECT RAISE(ABORT,'FW_STATE_IMMUTABLE'); END;
CREATE TRIGGER fw_migration_checkpoint_update BEFORE UPDATE ON fw_migration_checkpoints
BEGIN SELECT RAISE(ABORT,'FW_STATE_IMMUTABLE'); END;
CREATE TRIGGER fw_migration_checkpoint_delete BEFORE DELETE ON fw_migration_checkpoints
BEGIN SELECT RAISE(ABORT,'FW_STATE_IMMUTABLE'); END;
