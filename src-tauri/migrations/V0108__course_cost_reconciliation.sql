-- Operator-verified truth, never an automatic retry waiver. Immutable application audit.
CREATE TABLE course_cost_reconciliations (
    id TEXT PRIMARY KEY,
    course_id TEXT NOT NULL REFERENCES courses(id),
    revision INTEGER NOT NULL CHECK(revision BETWEEN 1 AND 9007199254740991),
    request_id TEXT NOT NULL,
    cost_revision INTEGER NOT NULL CHECK(cost_revision BETWEEN 1 AND 9007199254740991),
    approval_id TEXT NOT NULL,
    task_key TEXT NOT NULL,
    attempt INTEGER NOT NULL CHECK(attempt > 0),
    currency TEXT NOT NULL CHECK(length(currency)=3 AND currency NOT GLOB '*[^A-Z]*'),
    provider_request_id TEXT NOT NULL CHECK(length(provider_request_id) BETWEEN 1 AND 256),
    actual_micros INTEGER NOT NULL CHECK(actual_micros BETWEEN 0 AND 9007199254740991),
    usage TEXT NOT NULL CHECK(json_valid(usage)),
    provenance TEXT NOT NULL CHECK(length(trim(provenance)) BETWEEN 1 AND 4096),
    acknowledged INTEGER NOT NULL CHECK(acknowledged=1),
    previous_entry TEXT NOT NULL CHECK(json_valid(previous_entry)),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    UNIQUE(course_id,request_id),
    FOREIGN KEY(course_id,cost_revision) REFERENCES course_revisions(course_id,revision)
);
-- The two ledgers have different authorization FKs. This trigger supplies the
-- polymorphic identity constraint without weakening either original ledger.
CREATE TRIGGER course_cost_reconciliations_identity BEFORE INSERT ON course_cost_reconciliations
WHEN (SELECT COUNT(*) FROM (
    SELECT * FROM course_costs UNION ALL SELECT * FROM course_analysis_costs
) WHERE course_id=NEW.course_id AND request_id=NEW.request_id
    AND revision=NEW.cost_revision AND approval_id=NEW.approval_id
    AND task_key=NEW.task_key AND attempt=NEW.attempt AND currency=NEW.currency
    AND state='known' AND actual_micros=NEW.actual_micros AND usage=NEW.usage
    AND json_extract(usage,'$.provider_request_id')=NEW.provider_request_id) != 1
BEGIN
    SELECT RAISE(ABORT,'cost reconciliation identity mismatch');
END;
CREATE TRIGGER course_cost_reconciliations_no_update BEFORE UPDATE ON course_cost_reconciliations BEGIN
    SELECT RAISE(ABORT,'cost reconciliation audit is immutable');
END;
CREATE TRIGGER course_cost_reconciliations_no_delete BEFORE DELETE ON course_cost_reconciliations BEGIN
    SELECT RAISE(ABORT,'cost reconciliation audit is immutable');
END;
