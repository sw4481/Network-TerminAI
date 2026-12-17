//! Metadata/checkpoints only. No blob, crypto, vault, IPC or authority operations.
use crate::courses::artifacts::MAX_ARTIFACT_BYTES;
use crate::firewall_migration::{artifact, files};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use std::{fmt, sync::Arc};

const MAX_COUNTER: u32 = i32::MAX as u32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Input,
    ForeignKeys,
    Missing,
    Conflict,
    Ownership,
    State,
    Database,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Input => "FW_STATE_INPUT",
            Self::ForeignKeys => "FW_STATE_FOREIGN_KEYS",
            Self::Missing => "FW_STATE_MISSING",
            Self::Conflict => "FW_STATE_CONFLICT",
            Self::Ownership => "FW_STATE_OWNERSHIP",
            Self::State => "FW_STATE_TRANSITION",
            Self::Database => "FW_STATE_DATABASE",
        })
    }
}
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for Error {}
impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        if error.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
            Self::Conflict
        } else {
            Self::Database
        }
    }
}
type Result<T> = std::result::Result<T, Error>;
fn id(value: &str) -> Result<()> {
    artifact::validate_id(value).map_err(|_| Error::Input)
}
fn hash(value: &str) -> Result<()> {
    if value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(())
    } else {
        Err(Error::Input)
    }
}
fn positive(value: u32) -> Result<()> {
    if (1..=MAX_COUNTER).contains(&value) {
        Ok(())
    } else {
        Err(Error::Input)
    }
}
fn changed(count: usize) -> Result<()> {
    if count == 1 {
        Ok(())
    } else {
        Err(Error::Conflict)
    }
}

#[derive(Clone, Copy)]
pub enum Owner {
    Snapshot,
    #[allow(
        dead_code,
        reason = "Retained revision ownership for explicit artifact records"
    )]
    Revision,
    #[allow(
        dead_code,
        reason = "Retained run ownership for explicit artifact records"
    )]
    Run,
}
impl Owner {
    fn name(self) -> &'static str {
        match self {
            Self::Snapshot => "snapshot",
            Self::Revision => "revision",
            Self::Run => "run",
        }
    }
}
#[derive(Clone, Copy)]
#[allow(
    dead_code,
    reason = "Retained explicit approval action vocabulary; not automatic approval"
)]
pub enum Action {
    ReviewConversion,
    Stage,
    PrepareTarget,
    Assign,
    Deploy,
    Cleanup,
}
impl Action {
    #[allow(
        dead_code,
        reason = "Retained action serialization for explicit approval references"
    )]
    fn name(self) -> &'static str {
        match self {
            Self::ReviewConversion => "review_conversion",
            Self::Stage => "stage",
            Self::PrepareTarget => "prepare_target",
            Self::Assign => "assign",
            Self::Deploy => "deploy",
            Self::Cleanup => "cleanup",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobState {
    Running,
    Uncertain,
    Finished,
    Cancelled,
}
impl JobState {
    #[allow(
        dead_code,
        reason = "Retained explicit job-state serialization for checkpoint writes"
    )]
    fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Uncertain => "uncertain",
            Self::Finished => "finished",
            Self::Cancelled => "cancelled",
        }
    }
    fn parse(value: &str) -> rusqlite::Result<Self> {
        match value {
            "running" => Ok(Self::Running),
            "uncertain" => Ok(Self::Uncertain),
            "finished" => Ok(Self::Finished),
            "cancelled" => Ok(Self::Cancelled),
            _ => Err(rusqlite::Error::InvalidQuery),
        }
    }
}

pub struct ArtifactSpec<'a> {
    pub project_id: &'a str,
    pub id: &'a str,
    pub owner_id: &'a str,
    pub owner_kind: Owner,
    pub format: &'a str,
    pub format_version: u32,
    pub envelope_id: &'a str,
    pub key_version: u32,
    pub plaintext_bytes: u64,
    pub plaintext_sha256: &'a str,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Project {
    pub id: String,
    pub envelope_id: String,
    pub key_version: u32,
    pub state: String,
    pub revision_no: u32,
    pub current_revision_id: Option<String>,
}
#[derive(Debug, PartialEq, Eq)]
pub struct ArtifactMetadata {
    pub id: String,
    pub project_id: String,
    pub owner_id: String,
    pub owner_kind: String,
    pub format: String,
    pub format_version: u32,
    pub envelope_id: String,
    pub key_version: u32,
    pub plaintext_bytes: u64,
    pub plaintext_sha256: String,
    pub cipher_sha256: Option<String>,
    pub cipher_bytes: Option<u64>,
    pub state: String,
    pub job_attempt: Option<u32>,
    pub job_generation: Option<u32>,
}
#[derive(Debug, PartialEq, Eq)]
pub struct History {
    pub id: String,
    pub project_id: String,
    pub kind: String,
    pub artifact_id: String,
    pub content_sha256: String,
    pub subject_id: Option<String>,
    pub subject_sha256: Option<String>,
    pub parent_id: Option<String>,
    pub action: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub project_id: String,
    pub run_id: String,
    pub revision_id: String,
    pub attempt: u32,
    pub generation: u32,
    pub sequence: u32,
    pub state: JobState,
}
#[derive(Debug, PartialEq, Eq)]
#[allow(
    dead_code,
    reason = "Retained checkpoint metadata for explicit recovery inspection"
)]
pub struct Checkpoint {
    pub sequence: u32,
    pub artifact_id: String,
    pub state: JobState,
}
#[derive(Debug, PartialEq, Eq)]
#[allow(
    dead_code,
    reason = "Retained deletion blockers for explicit inspection, not automatic deletion"
)]
pub struct DeletionBlockers {
    pub active_or_uncertain_jobs: u64,
    pub incomplete_artifacts: u64,
}

fn project(conn: &Connection, project_id: &str) -> Result<Project> {
    conn.query_row("SELECT id,envelope_id,key_version,state,revision_no,current_revision_id FROM fw_migration_projects WHERE id=?1", [project_id], |r| Ok(Project { id:r.get(0)?, envelope_id:r.get(1)?, key_version:r.get(2)?, state:r.get(3)?, revision_no:r.get(4)?, current_revision_id:r.get(5)? })).optional()?.ok_or(Error::Missing)
}
fn active(conn: &Connection, project_id: &str) -> Result<Project> {
    let p = project(conn, project_id)?;
    if p.state != "active" {
        return Err(Error::State);
    }
    Ok(p)
}
fn artifact_row(
    conn: &Connection,
    project_id: &str,
    artifact_id: &str,
) -> Result<ArtifactMetadata> {
    conn.query_row("SELECT id,project_id,owner_id,owner_kind,format,format_version,envelope_id,key_version,plaintext_bytes,plaintext_sha256,cipher_sha256,cipher_bytes,state,job_attempt,job_generation FROM fw_migration_artifacts WHERE project_id=?1 AND id=?2", params![project_id,artifact_id], |r| Ok(ArtifactMetadata { id:r.get(0)?, project_id:r.get(1)?, owner_id:r.get(2)?, owner_kind:r.get(3)?, format:r.get(4)?, format_version:r.get(5)?, envelope_id:r.get(6)?, key_version:r.get(7)?, plaintext_bytes:r.get(8)?, plaintext_sha256:r.get(9)?, cipher_sha256:r.get(10)?, cipher_bytes:r.get(11)?, state:r.get(12)?, job_attempt:r.get(13)?, job_generation:r.get(14)? })).optional()?.ok_or(Error::Missing)
}
fn history_row(conn: &Connection, project_id: &str, record_id: &str) -> Result<History> {
    conn.query_row("SELECT id,project_id,kind,artifact_id,content_sha256,subject_id,subject_sha256,parent_id,action FROM fw_migration_history WHERE project_id=?1 AND id=?2", params![project_id,record_id], |r| Ok(History { id:r.get(0)?, project_id:r.get(1)?, kind:r.get(2)?, artifact_id:r.get(3)?, content_sha256:r.get(4)?, subject_id:r.get(5)?, subject_sha256:r.get(6)?, parent_id:r.get(7)?, action:r.get(8)? })).optional()?.ok_or(Error::Missing)
}
fn owned_artifact(
    conn: &Connection,
    project_id: &str,
    artifact_id: &str,
    owner_id: &str,
    owner_kind: &str,
    format: &str,
) -> Result<ArtifactMetadata> {
    let a = artifact_row(conn, project_id, artifact_id)?;
    if a.owner_id != owner_id || a.owner_kind != owner_kind || a.format != format {
        return Err(Error::Ownership);
    }
    if a.state != "finished" {
        return Err(Error::State);
    }
    Ok(a)
}
fn insert_history(conn: &Connection, h: &History) -> Result<()> {
    conn.execute("INSERT INTO fw_migration_history(id,project_id,kind,artifact_id,content_sha256,subject_id,subject_sha256,parent_id,action) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)", params![h.id,h.project_id,h.kind,h.artifact_id,h.content_sha256,h.subject_id,h.subject_sha256,h.parent_id,h.action])?;
    Ok(())
}
fn job_row(conn: &Connection, project_id: &str, run_id: &str) -> Result<Job> {
    conn.query_row("SELECT project_id,run_id,revision_id,attempt,generation,sequence,state FROM fw_migration_jobs WHERE project_id=?1 AND run_id=?2 ORDER BY attempt DESC LIMIT 1", params![project_id,run_id], |r| Ok(Job { project_id:r.get(0)?,run_id:r.get(1)?,revision_id:r.get(2)?,attempt:r.get(3)?,generation:r.get(4)?,sequence:r.get(5)?,state:JobState::parse(&r.get::<_,String>(6)?)? })).optional()?.ok_or(Error::Missing)
}

/// Count seam for native guards that already hold the connection: no recursive mutex lock.
/// Includes every project state; query failure must never be treated as zero references.
#[allow(
    dead_code,
    reason = "Retained envelope count for diagnostics, never vault deletion authorization"
)]
pub fn envelope_reference_count(conn: &Connection, envelope_id: &str) -> Result<u64> {
    // Foreign vault IDs retain their existing TEXT/exact-lookup contract.
    Ok(conn.query_row(
        "SELECT count(*) FROM fw_migration_projects WHERE envelope_id=?1",
        [envelope_id],
        |r| r.get(0),
    )?)
}

fn validate_artifact_spec(a: &ArtifactSpec<'_>, expected: Option<&Job>) -> Result<()> {
    positive(a.key_version)?;
    hash(a.plaintext_sha256)?;
    let ctx = artifact::Context::new(
        a.project_id,
        a.owner_kind.name(),
        a.owner_id,
        a.id,
        a.format,
        a.format_version,
    )
    .map_err(|_| Error::Input)?;
    files::checked_envelope_len(&ctx, a.plaintext_bytes).map_err(|_| Error::Input)?;
    if matches!(a.owner_kind, Owner::Run) != expected.is_some() {
        return Err(Error::Input);
    }
    Ok(())
}

/// Caller owns the transaction; no mutex/transaction lifecycle or I/O here.
/// Shared by ordinary reservations and atomic bootstrap slot admission.
pub(crate) fn reserve_artifact_on(
    conn: &Connection,
    a: &ArtifactSpec<'_>,
    expected: Option<&Job>,
) -> Result<()> {
    validate_artifact_spec(a, expected)?;
    let p = project(conn, a.project_id)?;
    if p.envelope_id != a.envelope_id || p.key_version != a.key_version {
        return Err(Error::Ownership);
    }
    if let Some(expected) = expected {
        let current = job_row(conn, a.project_id, a.owner_id)?;
        if current != *expected {
            return Err(Error::Conflict);
        }
        if !matches!(current.state, JobState::Running | JobState::Uncertain) {
            return Err(Error::State);
        }
        // Pending deletion still admits narrowly scoped late receipts for existing jobs.
        if p.state != "active" && a.format != "worker_message" {
            return Err(Error::State);
        }
    } else if p.state != "active" {
        return Err(Error::State);
    }
    conn.execute("INSERT INTO fw_migration_artifacts(id,project_id,owner_id,owner_kind,format,format_version,envelope_id,key_version,plaintext_bytes,plaintext_sha256,job_attempt,job_generation) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)", params![a.id,a.project_id,a.owner_id,a.owner_kind.name(),a.format,a.format_version,a.envelope_id,a.key_version,a.plaintext_bytes,a.plaintext_sha256,expected.map(|j|j.attempt),expected.map(|j|j.generation)])?;
    Ok(())
}

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}
impl Store {
    /// Native migrated connection only. Repositories do not issue trusted approvals.
    pub fn new(conn: Arc<Mutex<Connection>>) -> Result<Self> {
        if !conn
            .lock()
            .pragma_query_value(None, "foreign_keys", |r| r.get::<_, bool>(0))?
        {
            return Err(Error::ForeignKeys);
        }
        Ok(Self { conn })
    }
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Project creation from Unix-only intake")
    )]
    pub fn create_project(
        &self,
        project_id: &str,
        envelope_id: &str,
        key_version: u32,
    ) -> Result<()> {
        id(project_id)?;
        positive(key_version)?;
        self.conn.lock().execute(
            "INSERT INTO fw_migration_projects(id,envelope_id,key_version) VALUES (?1,?2,?3)",
            params![project_id, envelope_id, key_version],
        )?;
        Ok(())
    }
    pub fn project(&self, project_id: &str) -> Result<Project> {
        id(project_id)?;
        project(&self.conn.lock(), project_id)
    }
    /// Counts ALL project references, including pending deletion, even before blob creation.
    /// Caller MUST check before any external keyring deletion/replacement (FK alone is late).
    #[allow(
        dead_code,
        reason = "Retained envelope references for diagnostics, not vault deletion authority"
    )]
    pub fn envelope_references(&self, envelope_id: &str) -> Result<u64> {
        envelope_reference_count(&self.conn.lock(), envelope_id)
    }
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Owner reservation from Unix-only intake")
    )]
    pub fn reserve_owner(&self, project_id: &str, owner_id: &str, kind: Owner) -> Result<()> {
        id(project_id)?;
        id(owner_id)?;
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        active(&tx, project_id)?;
        tx.execute(
            "INSERT INTO fw_migration_owners(id,project_id,kind) VALUES (?1,?2,?3)",
            params![owner_id, project_id, kind.name()],
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn reserve_artifact(&self, a: &ArtifactSpec<'_>) -> Result<()> {
        self.reserve_artifact_at(a, None)
    }
    /// A fresh native job snapshot is mandatory; never rebind a stale worker to a retry.
    pub fn reserve_run_artifact(&self, expected: &Job, a: &ArtifactSpec<'_>) -> Result<()> {
        self.reserve_artifact_at(a, Some(expected))
    }
    fn reserve_artifact_at(&self, a: &ArtifactSpec<'_>, expected: Option<&Job>) -> Result<()> {
        // Preserve existing pre-lock validation/error priority. The borrowed helper
        // rechecks the same pure rules for callers that already own a transaction.
        validate_artifact_spec(a, expected)?;
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        reserve_artifact_on(&tx, a, expected)?;
        tx.commit()?;
        Ok(())
    }
    /// Records a descriptor CLAIM; performs no filesystem verification.
    pub fn mark_published(
        &self,
        project_id: &str,
        artifact_id: &str,
        cipher_hash: &str,
        cipher_bytes: u64,
    ) -> Result<()> {
        id(project_id)?;
        id(artifact_id)?;
        hash(cipher_hash)?;
        if cipher_bytes > MAX_ARTIFACT_BYTES {
            return Err(Error::Input);
        }
        changed(self.conn.lock().execute("UPDATE fw_migration_artifacts SET state='published',cipher_sha256=?3,cipher_bytes=?4 WHERE project_id=?1 AND id=?2 AND state='reserved' AND plaintext_bytes+44=?4", params![project_id,artifact_id,cipher_hash,cipher_bytes])?)
    }
    /// Metadata safe point only. The future service must verify the blob before calling.
    pub fn finish_publication(
        &self,
        project_id: &str,
        artifact_id: &str,
        expected_cipher_hash: &str,
    ) -> Result<()> {
        id(project_id)?;
        id(artifact_id)?;
        hash(expected_cipher_hash)?;
        changed(self.conn.lock().execute("UPDATE fw_migration_artifacts SET state='finished' WHERE project_id=?1 AND id=?2 AND state='published' AND cipher_sha256=?3", params![project_id,artifact_id,expected_cipher_hash])?)
    }
    pub fn artifact(&self, project_id: &str, artifact_id: &str) -> Result<ArtifactMetadata> {
        id(project_id)?;
        id(artifact_id)?;
        artifact_row(&self.conn.lock(), project_id, artifact_id)
    }
    /// Stable ID cursor, at most 128 rows. Never resumes, deletes or publishes anything.
    #[allow(
        dead_code,
        reason = "Retained recovery enumeration; no automatic replay"
    )]
    pub fn incomplete_publications(
        &self,
        project_id: &str,
        after_id: Option<&str>,
    ) -> Result<Vec<ArtifactMetadata>> {
        id(project_id)?;
        if let Some(value) = after_id {
            id(value)?;
        }
        let conn = self.conn.lock();
        project(&conn, project_id)?;
        let mut stmt = conn.prepare("SELECT id FROM fw_migration_artifacts WHERE project_id=?1 AND state!='finished' AND (?2 IS NULL OR id>?2) ORDER BY id LIMIT 128")?;
        let ids = stmt
            .query_map(params![project_id, after_id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        ids.iter()
            .map(|value| artifact_row(&conn, project_id, value))
            .collect()
    }
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Snapshot recording from Unix-only intake")
    )]
    pub fn record_snapshot(
        &self,
        project_id: &str,
        snapshot_id: &str,
        artifact_id: &str,
    ) -> Result<()> {
        id(project_id)?;
        id(snapshot_id)?;
        id(artifact_id)?;
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        active(&tx, project_id)?;
        let a = owned_artifact(
            &tx,
            project_id,
            artifact_id,
            snapshot_id,
            "snapshot",
            "source_text",
        )?;
        insert_history(
            &tx,
            &History {
                id: snapshot_id.into(),
                project_id: project_id.into(),
                kind: "snapshot".into(),
                artifact_id: artifact_id.into(),
                content_sha256: a.plaintext_sha256,
                subject_id: None,
                subject_sha256: None,
                parent_id: None,
                action: None,
            },
        )?;
        tx.commit()?;
        Ok(())
    }
    #[allow(
        dead_code,
        reason = "Retained explicit revision write; not automatic publication"
    )]
    pub fn append_revision(
        &self,
        project_id: &str,
        revision_id: &str,
        snapshot_id: &str,
        artifact_id: &str,
        expected_revision: u32,
    ) -> Result<()> {
        for value in [project_id, revision_id, snapshot_id, artifact_id] {
            id(value)?;
        }
        if expected_revision >= MAX_COUNTER {
            return Err(Error::Input);
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let p = active(&tx, project_id)?;
        if p.revision_no != expected_revision {
            return Err(Error::Conflict);
        }
        let snapshot = history_row(&tx, project_id, snapshot_id)?;
        if snapshot.kind != "snapshot" {
            return Err(Error::Ownership);
        }
        let a = owned_artifact(
            &tx,
            project_id,
            artifact_id,
            revision_id,
            "revision",
            "conversion_revision",
        )?;
        insert_history(
            &tx,
            &History {
                id: revision_id.into(),
                project_id: project_id.into(),
                kind: "revision".into(),
                artifact_id: artifact_id.into(),
                content_sha256: a.plaintext_sha256,
                subject_id: Some(snapshot_id.into()),
                subject_sha256: Some(snapshot.content_sha256),
                parent_id: p.current_revision_id,
                action: None,
            },
        )?;
        changed(tx.execute("UPDATE fw_migration_projects SET revision_no=revision_no+1,current_revision_id=?3 WHERE id=?1 AND revision_no=?2 AND state='active'", params![project_id,expected_revision,revision_id])?)?;
        tx.commit()?;
        Ok(())
    }
    #[allow(
        dead_code,
        reason = "Retained explicit manifest metadata write, not automatic approval"
    )]
    pub fn record_manifest(
        &self,
        project_id: &str,
        manifest_id: &str,
        revision_id: &str,
        artifact_id: &str,
    ) -> Result<()> {
        for value in [project_id, manifest_id, revision_id, artifact_id] {
            id(value)?;
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let p = active(&tx, project_id)?;
        if p.current_revision_id.as_deref() != Some(revision_id) {
            return Err(Error::Conflict);
        }
        let subject = history_row(&tx, project_id, revision_id)?;
        if subject.kind != "revision" {
            return Err(Error::Ownership);
        }
        let a = owned_artifact(
            &tx,
            project_id,
            artifact_id,
            revision_id,
            "revision",
            "execution_manifest",
        )?;
        insert_history(
            &tx,
            &History {
                id: manifest_id.into(),
                project_id: project_id.into(),
                kind: "manifest".into(),
                artifact_id: artifact_id.into(),
                content_sha256: a.plaintext_sha256,
                subject_id: Some(revision_id.into()),
                subject_sha256: Some(subject.content_sha256),
                parent_id: None,
                action: None,
            },
        )?;
        tx.commit()?;
        Ok(())
    }
    /// Stores an immutable protected approval REFERENCE, never issues authorization.
    /// Native issuer/semantic body/digest/target verification is a separate future boundary.
    #[allow(
        dead_code,
        reason = "Retained approval-reference metadata write; never grants target authority"
    )]
    pub fn record_approval_reference(
        &self,
        project_id: &str,
        approval_id: &str,
        subject_id: &str,
        artifact_id: &str,
        action: Action,
    ) -> Result<()> {
        for value in [project_id, approval_id, subject_id, artifact_id] {
            id(value)?;
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let p = active(&tx, project_id)?;
        let subject = history_row(&tx, project_id, subject_id)?;
        let (revision_id, format) = match (subject.kind.as_str(), action) {
            ("revision", Action::ReviewConversion) => (subject_id, "conversion_review"),
            (
                "manifest",
                Action::Stage
                | Action::PrepareTarget
                | Action::Assign
                | Action::Deploy
                | Action::Cleanup,
            ) => (
                subject.subject_id.as_deref().ok_or(Error::Ownership)?,
                "execution_approval",
            ),
            _ => return Err(Error::Ownership),
        };
        if p.current_revision_id.as_deref() != Some(revision_id) {
            return Err(Error::Conflict);
        }
        let a = owned_artifact(
            &tx,
            project_id,
            artifact_id,
            revision_id,
            "revision",
            format,
        )?;
        insert_history(
            &tx,
            &History {
                id: approval_id.into(),
                project_id: project_id.into(),
                kind: "approval".into(),
                artifact_id: artifact_id.into(),
                content_sha256: a.plaintext_sha256,
                subject_id: Some(subject_id.into()),
                subject_sha256: Some(subject.content_sha256),
                parent_id: None,
                action: Some(action.name().into()),
            },
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn history(&self, project_id: &str, record_id: &str) -> Result<History> {
        id(project_id)?;
        id(record_id)?;
        history_row(&self.conn.lock(), project_id, record_id)
    }
    #[allow(
        dead_code,
        reason = "Retained explicit CAS attempt start; no automatic execution"
    )]
    pub fn start_attempt(
        &self,
        project_id: &str,
        run_id: &str,
        revision_id: &str,
        expected_previous_attempt: u32,
    ) -> Result<Job> {
        for value in [project_id, run_id, revision_id] {
            id(value)?;
        }
        if expected_previous_attempt >= MAX_COUNTER {
            return Err(Error::Input);
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let p = active(&tx, project_id)?;
        if p.current_revision_id.as_deref() != Some(revision_id) {
            return Err(Error::Conflict);
        }
        let previous = match job_row(&tx, project_id, run_id) {
            Ok(job) => Some(job),
            Err(Error::Missing) => None,
            Err(error) => return Err(error),
        };
        if let Some(previous) = previous {
            if previous.attempt != expected_previous_attempt || previous.revision_id != revision_id
            {
                return Err(Error::Conflict);
            }
            if !matches!(previous.state, JobState::Finished | JobState::Cancelled) {
                return Err(Error::State);
            }
        } else {
            if expected_previous_attempt != 0 {
                return Err(Error::Conflict);
            }
            let existing: Option<(String, String)> = tx
                .query_row(
                    "SELECT project_id,kind FROM fw_migration_owners WHERE id=?1",
                    [run_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            match existing {
                Some((owner_project, kind)) if owner_project == project_id && kind == "run" => (),
                Some(_) => return Err(Error::Ownership),
                None => {
                    tx.execute(
                        "INSERT INTO fw_migration_owners(id,project_id,kind) VALUES (?1,?2,'run')",
                        params![run_id, project_id],
                    )?;
                }
            }
        }
        let attempt = expected_previous_attempt + 1;
        // ponytail: generation equals attempt; separate when same-attempt reattachment exists.
        tx.execute("INSERT INTO fw_migration_jobs(project_id,run_id,attempt,generation,revision_id) VALUES (?1,?2,?3,?3,?4)",params![project_id,run_id,attempt,revision_id])?;
        let job = job_row(&tx, project_id, run_id)?;
        tx.commit()?;
        Ok(job)
    }
    /// Metadata recovery page only; never schedules or resumes these attempts.
    #[allow(
        dead_code,
        reason = "Retained read-only job recovery enumeration; no automatic replay"
    )]
    pub fn incomplete_jobs(
        &self,
        project_id: &str,
        after_run_id: Option<&str>,
    ) -> Result<Vec<Job>> {
        id(project_id)?;
        if let Some(value) = after_run_id {
            id(value)?;
        }
        let conn = self.conn.lock();
        project(&conn, project_id)?;
        let mut stmt = conn.prepare("SELECT DISTINCT run_id FROM fw_migration_jobs WHERE project_id=?1 AND state IN ('running','uncertain') AND (?2 IS NULL OR run_id>?2) ORDER BY run_id LIMIT 128")?;
        let ids = stmt
            .query_map(params![project_id, after_run_id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        ids.iter()
            .map(|value| job_row(&conn, project_id, value))
            .collect()
    }
    pub fn job(&self, project_id: &str, run_id: &str) -> Result<Job> {
        id(project_id)?;
        id(run_id)?;
        job_row(&self.conn.lock(), project_id, run_id)
    }
    #[allow(
        dead_code,
        reason = "Retained explicit job checkpoint write; no automatic replay"
    )]
    pub fn checkpoint(&self, expected: &Job, artifact_id: &str, state: JobState) -> Result<Job> {
        for value in [
            &expected.project_id,
            &expected.run_id,
            &expected.revision_id,
        ] {
            id(value)?;
        }
        id(artifact_id)?;
        positive(expected.attempt)?;
        positive(expected.generation)?;
        if expected.sequence >= MAX_COUNTER {
            return Err(Error::Input);
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let current = job_row(&tx, &expected.project_id, &expected.run_id)?;
        if current != *expected {
            return Err(Error::Conflict);
        }
        // ponytail: uncertainty stays sticky until a reviewed reconciliation API exists.
        if !matches!(current.state, JobState::Running)
            && !(current.state == JobState::Uncertain && state == JobState::Uncertain)
        {
            return Err(Error::State);
        }
        let receipt = owned_artifact(
            &tx,
            &current.project_id,
            artifact_id,
            &current.run_id,
            "run",
            "worker_message",
        )?;
        if receipt.job_attempt != Some(current.attempt)
            || receipt.job_generation != Some(current.generation)
        {
            return Err(Error::Conflict);
        }
        let sequence = current.sequence + 1;
        tx.execute("INSERT INTO fw_migration_checkpoints(project_id,run_id,attempt,generation,sequence,artifact_id,state) VALUES (?1,?2,?3,?4,?5,?6,?7)",params![current.project_id,current.run_id,current.attempt,current.generation,sequence,artifact_id,state.name()])?;
        changed(tx.execute("UPDATE fw_migration_jobs SET sequence=?5,state=?6 WHERE project_id=?1 AND run_id=?2 AND attempt=?3 AND generation=?4 AND sequence=?7",params![current.project_id,current.run_id,current.attempt,current.generation,sequence,state.name(),current.sequence])?)?;
        let job = job_row(&tx, &current.project_id, &current.run_id)?;
        tx.commit()?;
        Ok(job)
    }
    #[allow(
        dead_code,
        reason = "Retained read-only checkpoint history for explicit recovery"
    )]
    pub fn checkpoints(&self, job: &Job, after_sequence: u32) -> Result<Vec<Checkpoint>> {
        id(&job.project_id)?;
        id(&job.run_id)?;
        positive(job.attempt)?;
        positive(job.generation)?;
        if after_sequence > MAX_COUNTER {
            return Err(Error::Input);
        }
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT sequence,artifact_id,state FROM fw_migration_checkpoints WHERE project_id=?1 AND run_id=?2 AND attempt=?3 AND generation=?4 AND sequence>?5 ORDER BY sequence LIMIT 128")?;
        let result = stmt
            .query_map(
                params![
                    job.project_id,
                    job.run_id,
                    job.attempt,
                    job.generation,
                    after_sequence
                ],
                |r| {
                    Ok(Checkpoint {
                        sequence: r.get(0)?,
                        artifact_id: r.get(1)?,
                        state: JobState::parse(&r.get::<_, String>(2)?)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(result)
    }
    /// Records pending deletion, retaining every key reference, artifact and receipt.
    /// No delete/GC API exists. A zero blocker count is NOT permission to erase history.
    #[allow(
        dead_code,
        reason = "Retained explicit guarded deletion request; never automatically invoked"
    )]
    pub fn request_deletion(&self, project_id: &str) -> Result<DeletionBlockers> {
        id(project_id)?;
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        project(&tx, project_id)?;
        tx.execute(
            "UPDATE fw_migration_projects SET state='pending_delete' WHERE id=?1",
            [project_id],
        )?;
        let result = DeletionBlockers {
            active_or_uncertain_jobs:tx.query_row("SELECT count(*) FROM fw_migration_jobs WHERE project_id=?1 AND state IN ('running','uncertain')",[project_id],|r|r.get(0))?,
            incomplete_artifacts:tx.query_row("SELECT count(*) FROM fw_migration_artifacts WHERE project_id=?1 AND state!='finished'",[project_id],|r|r.get(0))?,
        };
        tx.commit()?;
        Ok(result)
    }
}
