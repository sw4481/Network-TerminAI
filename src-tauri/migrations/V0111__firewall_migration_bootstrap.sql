-- Snapshot-bound read-only bootstrap metadata. Not process or body authority.
CREATE TABLE fw_migration_bootstrap_attempts (
    project_id TEXT NOT NULL REFERENCES fw_migration_projects(id) ON DELETE RESTRICT,
    job_id TEXT NOT NULL CHECK(length(job_id) BETWEEN 1 AND 128 AND job_id NOT GLOB '*[^A-Za-z0-9_-]*'),
    attempt INTEGER NOT NULL CHECK(attempt BETWEEN 1 AND 2147483647),
    generation INTEGER NOT NULL CHECK(generation=attempt),
    process_token TEXT NOT NULL UNIQUE CHECK(length(process_token) BETWEEN 1 AND 128 AND process_token NOT GLOB '*[^A-Za-z0-9_-]*'),
    kind TEXT NOT NULL CHECK(kind IN ('discover','analyze')),
    snapshot_id TEXT NOT NULL,
    source_artifact_id TEXT NOT NULL,
    source_sha256 TEXT NOT NULL CHECK(length(source_sha256)=64 AND source_sha256 NOT GLOB '*[^0-9a-f]*'),
    source_bytes INTEGER NOT NULL CHECK(source_bytes BETWEEN 0 AND 268435412),
    analysis_inputs_artifact_id TEXT,
    parent_revision_id TEXT,
    expected_revision_no INTEGER CHECK(expected_revision_no BETWEEN 0 AND 2147483647),
    output_slot_id TEXT NOT NULL UNIQUE CHECK(length(output_slot_id) BETWEEN 1 AND 128 AND output_slot_id NOT GLOB '*[^A-Za-z0-9_-]*'),
    output_artifact_id TEXT NOT NULL UNIQUE CHECK(length(output_artifact_id) BETWEEN 1 AND 128 AND output_artifact_id NOT GLOB '*[^A-Za-z0-9_-]*'),
    output_format TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'running' CHECK(state IN ('running','publishing','finished','failed','cancelled','interrupted')),
    state_version INTEGER NOT NULL DEFAULT 0 CHECK(state_version BETWEEN 0 AND 2147483647),
    last_sequence INTEGER NOT NULL DEFAULT 0 CHECK(last_sequence BETWEEN 0 AND 2147483647),
    result_artifact_id TEXT,
    result_sha256 TEXT CHECK(length(result_sha256)=64 AND result_sha256 NOT GLOB '*[^0-9a-f]*'),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY(project_id,job_id,attempt),
    UNIQUE(project_id,job_id,attempt,output_slot_id,output_artifact_id,output_format),
    FOREIGN KEY(project_id,snapshot_id) REFERENCES fw_migration_history(project_id,id) ON DELETE RESTRICT,
    FOREIGN KEY(project_id,source_artifact_id) REFERENCES fw_migration_artifacts(project_id,id) ON DELETE RESTRICT,
    FOREIGN KEY(project_id,analysis_inputs_artifact_id) REFERENCES fw_migration_artifacts(project_id,id) ON DELETE RESTRICT,
    FOREIGN KEY(project_id,parent_revision_id) REFERENCES fw_migration_history(project_id,id) ON DELETE RESTRICT,
    FOREIGN KEY(project_id,result_artifact_id) REFERENCES fw_migration_artifacts(project_id,id) ON DELETE RESTRICT,
    CHECK((kind='discover' AND analysis_inputs_artifact_id IS NULL AND parent_revision_id IS NULL AND expected_revision_no IS NULL AND output_format='source_inventory')
       OR (kind='analyze' AND analysis_inputs_artifact_id IS NOT NULL AND expected_revision_no IS NOT NULL AND output_format='source_assessment'
           AND ((parent_revision_id IS NULL AND expected_revision_no=0) OR (parent_revision_id IS NOT NULL AND expected_revision_no>0)))),
    CHECK((state='finished' AND result_artifact_id IS NOT NULL AND result_artifact_id=output_artifact_id AND result_sha256 IS NOT NULL)
       OR (state!='finished' AND result_artifact_id IS NULL AND result_sha256 IS NULL))
);
CREATE INDEX fw_migration_bootstrap_recovery ON fw_migration_bootstrap_attempts(project_id,state,job_id,attempt);

CREATE TABLE fw_migration_bootstrap_outputs (
    slot_id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL,
    job_id TEXT NOT NULL,
    attempt INTEGER NOT NULL,
    artifact_id TEXT NOT NULL UNIQUE,
    format TEXT NOT NULL CHECK(format IN ('source_inventory','source_assessment')),
    plaintext_bytes INTEGER NOT NULL CHECK(plaintext_bytes BETWEEN 0 AND 134217728),
    plaintext_sha256 TEXT NOT NULL CHECK(length(plaintext_sha256)=64 AND plaintext_sha256 NOT GLOB '*[^0-9a-f]*'),
    worker_sequence INTEGER NOT NULL CHECK(worker_sequence BETWEEN 1 AND 2147483647),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    FOREIGN KEY(project_id,job_id,attempt,slot_id,artifact_id,format)
        REFERENCES fw_migration_bootstrap_attempts(project_id,job_id,attempt,output_slot_id,output_artifact_id,output_format) ON DELETE RESTRICT,
    FOREIGN KEY(project_id,artifact_id) REFERENCES fw_migration_artifacts(project_id,id) ON DELETE RESTRICT
);
CREATE INDEX fw_migration_bootstrap_output_project ON fw_migration_bootstrap_outputs(project_id);

CREATE TRIGGER fw_migration_bootstrap_immutable BEFORE UPDATE ON fw_migration_bootstrap_attempts
WHEN NEW.project_id IS NOT OLD.project_id OR NEW.job_id IS NOT OLD.job_id OR NEW.attempt IS NOT OLD.attempt OR NEW.generation IS NOT OLD.generation
 OR NEW.process_token IS NOT OLD.process_token OR NEW.kind IS NOT OLD.kind OR NEW.snapshot_id IS NOT OLD.snapshot_id
 OR NEW.source_artifact_id IS NOT OLD.source_artifact_id OR NEW.source_sha256 IS NOT OLD.source_sha256 OR NEW.source_bytes IS NOT OLD.source_bytes
 OR NEW.analysis_inputs_artifact_id IS NOT OLD.analysis_inputs_artifact_id OR NEW.parent_revision_id IS NOT OLD.parent_revision_id
 OR NEW.expected_revision_no IS NOT OLD.expected_revision_no OR NEW.output_slot_id IS NOT OLD.output_slot_id
 OR NEW.output_artifact_id IS NOT OLD.output_artifact_id OR NEW.output_format IS NOT OLD.output_format OR NEW.created_at IS NOT OLD.created_at
 OR NEW.state_version!=OLD.state_version+1
 OR NOT ((OLD.state='running' AND NEW.state='publishing' AND NEW.last_sequence=OLD.last_sequence+1)
      OR (OLD.state='publishing' AND NEW.state='finished' AND NEW.last_sequence=OLD.last_sequence+1)
      OR (OLD.state IN ('running','publishing') AND NEW.state IN ('failed','cancelled','interrupted') AND NEW.last_sequence=OLD.last_sequence))
BEGIN SELECT RAISE(ABORT,'FW_BOOTSTRAP_IMMUTABLE'); END;
CREATE TRIGGER fw_migration_bootstrap_attempt_delete BEFORE DELETE ON fw_migration_bootstrap_attempts
BEGIN SELECT RAISE(ABORT,'FW_BOOTSTRAP_RETAINED'); END;
CREATE TRIGGER fw_migration_bootstrap_output_update BEFORE UPDATE ON fw_migration_bootstrap_outputs
BEGIN SELECT RAISE(ABORT,'FW_BOOTSTRAP_IMMUTABLE'); END;
CREATE TRIGGER fw_migration_bootstrap_output_delete BEFORE DELETE ON fw_migration_bootstrap_outputs
BEGIN SELECT RAISE(ABORT,'FW_BOOTSTRAP_RETAINED'); END;
