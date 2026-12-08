-- Native caller observations only, never proof that all descendants are gone.
-- Missing row is UNKNOWN. All observations remain retained with their exact attempt.
CREATE TABLE fw_migration_bootstrap_cleanup (
    project_id TEXT NOT NULL,
    job_id TEXT NOT NULL,
    attempt INTEGER NOT NULL,
    leader_reaped INTEGER NOT NULL CHECK(typeof(leader_reaped)='integer' AND leader_reaped IN (0,1)),
    group_signal TEXT NOT NULL CHECK(group_signal IN ('delivered','absent','permission_unconfirmed')),
    PRIMARY KEY(project_id,job_id,attempt),
    FOREIGN KEY(project_id,job_id,attempt)
        REFERENCES fw_migration_bootstrap_attempts(project_id,job_id,attempt) ON DELETE RESTRICT
);
CREATE TRIGGER fw_migration_bootstrap_cleanup_update BEFORE UPDATE ON fw_migration_bootstrap_cleanup
BEGIN SELECT RAISE(ABORT,'FW_BOOTSTRAP_IMMUTABLE'); END;
CREATE TRIGGER fw_migration_bootstrap_cleanup_delete BEFORE DELETE ON fw_migration_bootstrap_cleanup
BEGIN SELECT RAISE(ABORT,'FW_BOOTSTRAP_RETAINED'); END;
-- REPLACE must not bypass retention even when recursive_triggers is disabled.
CREATE TRIGGER fw_migration_bootstrap_cleanup_duplicate BEFORE INSERT ON fw_migration_bootstrap_cleanup
WHEN EXISTS (SELECT 1 FROM fw_migration_bootstrap_cleanup
             WHERE project_id=NEW.project_id AND job_id=NEW.job_id AND attempt=NEW.attempt)
BEGIN SELECT RAISE(ABORT,'FW_BOOTSTRAP_IMMUTABLE'); END;
