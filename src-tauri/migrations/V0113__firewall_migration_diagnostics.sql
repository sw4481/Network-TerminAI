-- Fixed source-free failure observations, atomically written with the owned stop CAS.
-- Historical rows intentionally stay NULL: terminal state cannot recover an old reason.
ALTER TABLE fw_migration_bootstrap_attempts ADD COLUMN diagnostic_code TEXT
CHECK(diagnostic_code IS NULL OR (state IN ('failed','cancelled','interrupted') AND diagnostic_code IN (
 'FW_DIAG_WORKER_INVALID_PROTOCOL','FW_DIAG_WORKER_SOURCE_HASH_MISMATCH',
 'FW_DIAG_WORKER_INPUTS_HASH_MISMATCH','FW_DIAG_WORKER_INVALID_SOURCE',
 'FW_DIAG_WORKER_INVALID_ANALYSIS_INPUTS','FW_DIAG_WORKER_ANALYSIS_FAILED',
 'FW_DIAG_WORKER_OUTPUT_LIMIT','FW_DIAG_METADATA','FW_DIAG_BINDING',
 'FW_DIAG_BODY_VALIDATION','FW_DIAG_PUBLICATION','FW_DIAG_TIMEOUT',
 'FW_DIAG_TRANSPORT','FW_DIAG_STARTUP','FW_DIAG_PROTOCOL','FW_DIAG_EXIT',
 'FW_DIAG_SPAWN','FW_DIAG_REPAIR','FW_DIAG_LOCKED','FW_DIAG_UNSUPPORTED',
 'FW_DIAG_CANCELLED','FW_DIAG_CLEANUP')));
ALTER TABLE fw_migration_bootstrap_attempts ADD COLUMN diagnostic_stage TEXT
CHECK((diagnostic_code IS NULL AND diagnostic_stage IS NULL) OR
 (diagnostic_code IS NOT NULL AND diagnostic_stage IS NOT NULL AND diagnostic_stage IN (
 'source','inputs','worker','output_validation','publication','metadata','runtime')));
-- V0111's immutable transition trigger already rejects EVERY post-terminal UPDATE.
