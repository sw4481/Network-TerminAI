//! Snapshot-bound bootstrap metadata only; no process, body or execution authority.
use crate::firewall_migration::{
    artifact, files,
    store::{reserve_artifact_on, ArtifactSpec, Owner},
};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use std::{fmt, sync::Arc};
const MAX: u32 = i32::MAX as u32;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Discover,
    Analyze,
}
impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Discover => "discover",
            Self::Analyze => "analyze",
        }
    }
    fn format(self) -> &'static str {
        match self {
            Self::Discover => "source_inventory",
            Self::Analyze => "source_assessment",
        }
    }
    fn parse(s: &str) -> rusqlite::Result<Self> {
        match s {
            "discover" => Ok(Self::Discover),
            "analyze" => Ok(Self::Analyze),
            _ => Err(rusqlite::Error::InvalidQuery),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Publishing,
    Finished,
    Failed,
    Cancelled,
    Interrupted,
}
impl State {
    fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Publishing => "publishing",
            Self::Finished => "finished",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }
    fn parse(s: &str) -> rusqlite::Result<Self> {
        match s {
            "running" => Ok(Self::Running),
            "publishing" => Ok(Self::Publishing),
            "finished" => Ok(Self::Finished),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            "interrupted" => Ok(Self::Interrupted),
            _ => Err(rusqlite::Error::InvalidQuery),
        }
    }
}
/// Fixed source-free diagnostics only. Never accepts worker text or exception payloads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticCode {
    WorkerInvalidProtocol,
    WorkerSourceHashMismatch,
    WorkerInputsHashMismatch,
    WorkerInvalidSource,
    WorkerInvalidAnalysisInputs,
    WorkerAnalysisFailed,
    WorkerOutputLimit,
    Metadata,
    Binding,
    BodyValidation,
    Publication,
    Timeout,
    Transport,
    Startup,
    Protocol,
    Exit,
    Spawn,
    Repair,
    Locked,
    Unsupported,
    Cancelled,
    Cleanup,
}
impl DiagnosticCode {
    pub fn name(self) -> &'static str {
        match self {
            Self::WorkerInvalidProtocol => "FW_DIAG_WORKER_INVALID_PROTOCOL",
            Self::WorkerSourceHashMismatch => "FW_DIAG_WORKER_SOURCE_HASH_MISMATCH",
            Self::WorkerInputsHashMismatch => "FW_DIAG_WORKER_INPUTS_HASH_MISMATCH",
            Self::WorkerInvalidSource => "FW_DIAG_WORKER_INVALID_SOURCE",
            Self::WorkerInvalidAnalysisInputs => "FW_DIAG_WORKER_INVALID_ANALYSIS_INPUTS",
            Self::WorkerAnalysisFailed => "FW_DIAG_WORKER_ANALYSIS_FAILED",
            Self::WorkerOutputLimit => "FW_DIAG_WORKER_OUTPUT_LIMIT",
            Self::Metadata => "FW_DIAG_METADATA",
            Self::Binding => "FW_DIAG_BINDING",
            Self::BodyValidation => "FW_DIAG_BODY_VALIDATION",
            Self::Publication => "FW_DIAG_PUBLICATION",
            Self::Timeout => "FW_DIAG_TIMEOUT",
            Self::Transport => "FW_DIAG_TRANSPORT",
            Self::Startup => "FW_DIAG_STARTUP",
            Self::Protocol => "FW_DIAG_PROTOCOL",
            Self::Exit => "FW_DIAG_EXIT",
            Self::Spawn => "FW_DIAG_SPAWN",
            Self::Repair => "FW_DIAG_REPAIR",
            Self::Locked => "FW_DIAG_LOCKED",
            Self::Unsupported => "FW_DIAG_UNSUPPORTED",
            Self::Cancelled => "FW_DIAG_CANCELLED",
            Self::Cleanup => "FW_DIAG_CLEANUP",
        }
    }
    fn parse(s: &str) -> rusqlite::Result<Self> {
        [
            Self::WorkerInvalidProtocol,
            Self::WorkerSourceHashMismatch,
            Self::WorkerInputsHashMismatch,
            Self::WorkerInvalidSource,
            Self::WorkerInvalidAnalysisInputs,
            Self::WorkerAnalysisFailed,
            Self::WorkerOutputLimit,
            Self::Metadata,
            Self::Binding,
            Self::BodyValidation,
            Self::Publication,
            Self::Timeout,
            Self::Transport,
            Self::Startup,
            Self::Protocol,
            Self::Exit,
            Self::Spawn,
            Self::Repair,
            Self::Locked,
            Self::Unsupported,
            Self::Cancelled,
            Self::Cleanup,
        ]
        .into_iter()
        .find(|code| code.name() == s)
        .ok_or(rusqlite::Error::InvalidQuery)
    }
}
impl fmt::Debug for DiagnosticCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticStage {
    Source,
    Inputs,
    Worker,
    OutputValidation,
    Publication,
    Metadata,
    Runtime,
}
impl DiagnosticStage {
    pub fn name(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Inputs => "inputs",
            Self::Worker => "worker",
            Self::OutputValidation => "output_validation",
            Self::Publication => "publication",
            Self::Metadata => "metadata",
            Self::Runtime => "runtime",
        }
    }
    fn parse(s: &str) -> rusqlite::Result<Self> {
        [
            Self::Source,
            Self::Inputs,
            Self::Worker,
            Self::OutputValidation,
            Self::Publication,
            Self::Metadata,
            Self::Runtime,
        ]
        .into_iter()
        .find(|stage| stage.name() == s)
        .ok_or(rusqlite::Error::InvalidQuery)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: DiagnosticCode,
    pub stage: DiagnosticStage,
}
impl Diagnostic {
    fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Option<Self>> {
        match (
            r.get::<_, Option<String>>(21)?,
            r.get::<_, Option<String>>(22)?,
        ) {
            (None, None) => Ok(None),
            (Some(code), Some(stage)) => Ok(Some(Self {
                code: DiagnosticCode::parse(&code)?,
                stage: DiagnosticStage::parse(&stage)?,
            })),
            _ => Err(rusqlite::Error::InvalidQuery),
        }
    }
}
#[derive(Clone, Copy)]
pub struct Parent<'a> {
    pub revision_id: Option<&'a str>,
    pub revision_no: u32,
}
#[derive(Clone, Copy)]
pub struct Start<'a> {
    pub project_id: &'a str,
    pub snapshot_id: &'a str,
    pub source_artifact_id: &'a str,
    pub kind: Kind,
    pub analysis_inputs_artifact_id: Option<&'a str>,
    pub parent: Option<Parent<'a>>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attempt {
    pub project_id: String,
    pub job_id: String,
    pub attempt: u32,
    pub generation: u32,
    pub process_token: String,
    pub kind: Kind,
    pub snapshot_id: String,
    pub source_artifact_id: String,
    pub source_sha256: String,
    pub source_bytes: u64,
    pub analysis_inputs_artifact_id: Option<String>,
    pub parent_revision_id: Option<String>,
    pub expected_revision_no: Option<u32>,
    pub output_slot_id: String,
    pub output_artifact_id: String,
    pub output_format: String,
    pub state: State,
    pub version: u32,
    pub last_sequence: u32,
    pub result_artifact_id: Option<String>,
    pub result_sha256: Option<String>,
    pub diagnostic: Option<Diagnostic>,
}
#[derive(Clone, Copy)]
pub struct OutputClaim<'a> {
    pub project_id: &'a str,
    pub snapshot_id: &'a str,
    pub job_id: &'a str,
    pub attempt: u32,
    pub generation: u32,
    pub process_token: &'a str,
    pub sequence: u32,
    pub slot_id: &'a str,
    pub format: &'a str,
    pub plaintext_bytes: u64,
    pub plaintext_sha256: &'a str,
}
#[derive(Debug)]
pub struct Output {
    pub slot_id: String,
    pub artifact_id: String,
    pub format: String,
    pub plaintext_bytes: u64,
    pub plaintext_sha256: String,
}
/// Native-reported group signal outcome; no outcome proves descendants are gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupSignal {
    /// Signal call succeeded; not proof every descendant received it or exited.
    Delivered,
    /// Group absent at the signal call; escaped descendants remain unproven.
    Absent,
    /// Permission outcome left signal delivery unconfirmed, even if leader reaping succeeded.
    PermissionUnconfirmed,
}
impl GroupSignal {
    fn name(self) -> &'static str {
        match self {
            Self::Delivered => "delivered",
            Self::Absent => "absent",
            Self::PermissionUnconfirmed => "permission_unconfirmed",
        }
    }
    fn parse(s: &str) -> rusqlite::Result<Self> {
        match s {
            "delivered" => Ok(Self::Delivered),
            "absent" => Ok(Self::Absent),
            "permission_unconfirmed" => Ok(Self::PermissionUnconfirmed),
            _ => Err(rusqlite::Error::InvalidQuery),
        }
    }
}
/// Retained caller facts, not OS proof, body admission or mutation approval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CleanupObservation {
    pub leader_reaped: bool,
    pub group_signal: GroupSignal,
}
impl CleanupObservation {
    /// Every outcome leaves descendant cleanup unconfirmed; inspect group_signal for delivery facts.
    #[allow(
        dead_code,
        reason = "Retained explicit cleanup warning for callers inspecting status"
    )]
    pub fn warning(self) -> &'static str {
        "FW_BOOTSTRAP_CLEANUP_UNCONFIRMED"
    }
}
#[derive(Debug)]
#[allow(
    dead_code,
    reason = "Retained deletion blockers for explicit caller inspection, not automatic deletion"
)]
pub struct Blockers {
    pub active_attempts: u64,
    pub retained_attempts: u64,
    pub output_bindings: u64,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Input,
    Missing,
    Conflict,
    Identity,
    Parent,
    State,
    Bounds,
    Metadata,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Input => "FW_BOOTSTRAP_INPUT",
            Self::Missing => "FW_BOOTSTRAP_MISSING",
            Self::Conflict => "FW_BOOTSTRAP_CONFLICT",
            Self::Identity => "FW_BOOTSTRAP_IDENTITY",
            Self::Parent => "FW_BOOTSTRAP_PARENT",
            Self::State => "FW_BOOTSTRAP_STATE",
            Self::Bounds => "FW_BOOTSTRAP_BOUNDS",
            Self::Metadata => "FW_BOOTSTRAP_METADATA",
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
    fn from(e: rusqlite::Error) -> Self {
        if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
            Self::Conflict
        } else {
            Self::Metadata
        }
    }
}
type Result<T> = std::result::Result<T, Error>;
fn id(s: &str) -> Result<()> {
    artifact::validate_id(s).map_err(|_| Error::Input)
}
fn hash(s: &str) -> Result<()> {
    if s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(())
    } else {
        Err(Error::Input)
    }
}
fn changed(n: usize) -> Result<()> {
    if n == 1 {
        Ok(())
    } else {
        Err(Error::Conflict)
    }
}
fn next(n: u32) -> Result<u32> {
    n.checked_add(1).filter(|n| *n <= MAX).ok_or(Error::Bounds)
}
fn shape(s: &Start<'_>) -> Result<()> {
    for v in [s.project_id, s.snapshot_id, s.source_artifact_id] {
        id(v)?;
    }
    if let Some(v) = s.analysis_inputs_artifact_id {
        id(v)?;
    }
    match (s.kind, s.analysis_inputs_artifact_id, s.parent) {
        (Kind::Discover, None, None) => Ok(()),
        (Kind::Analyze, Some(_), Some(p)) => {
            if p.revision_no > MAX || (p.revision_id.is_none() != (p.revision_no == 0)) {
                return Err(Error::Input);
            }
            if let Some(v) = p.revision_id {
                id(v)?;
            }
            Ok(())
        }
        _ => Err(Error::Input),
    }
}
struct Project {
    state: String,
    revision_id: Option<String>,
    revision_no: u32,
    envelope_id: String,
    key_version: u32,
}
fn project(c: &Connection, p: &str) -> Result<Project> {
    c.query_row("SELECT state,current_revision_id,revision_no,envelope_id,key_version FROM fw_migration_projects WHERE id=?1",[p],|r|Ok(Project {state:r.get(0)?,revision_id:r.get(1)?,revision_no:r.get(2)?,envelope_id:r.get(3)?,key_version:r.get(4)?})).optional()?.ok_or(Error::Missing)
}
fn protected(
    c: &Connection,
    p: &Project,
    project_id: &str,
    artifact_id: &str,
    snapshot: &str,
    format: &str,
) -> Result<(String, u64)> {
    let row:Option<(String,u64,String,String,String,u32,String,u32,String)>=c.query_row("SELECT plaintext_sha256,plaintext_bytes,owner_id,owner_kind,format,format_version,envelope_id,key_version,state FROM fw_migration_artifacts WHERE project_id=?1 AND id=?2",params![project_id,artifact_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?))).optional()?;
    let (digest, bytes, owner, kind, role, version, envelope, key_version, state) =
        row.ok_or(Error::Missing)?;
    if owner != snapshot
        || kind != "snapshot"
        || role != format
        || version != 1
        || envelope != p.envelope_id
        || key_version != p.key_version
    {
        return Err(Error::Identity);
    }
    if state != "finished" {
        return Err(Error::State);
    }
    hash(&digest)?;
    let ctx = artifact::Context::new(project_id, "snapshot", snapshot, artifact_id, format, 1)
        .map_err(|_| Error::Identity)?;
    files::checked_envelope_len(&ctx, bytes).map_err(|_| Error::Bounds)?;
    Ok((digest, bytes))
}
struct Source {
    project: Project,
    sha256: String,
    bytes: u64,
}
fn references(c: &Connection, s: &Start<'_>) -> Result<Source> {
    let p = project(c, s.project_id)?;
    if p.state != "active" {
        return Err(Error::State);
    }
    let snapshot:Option<(String,String)>=c.query_row("SELECT artifact_id,content_sha256 FROM fw_migration_history WHERE project_id=?1 AND id=?2 AND kind='snapshot'",params![s.project_id,s.snapshot_id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let (source_id, snapshot_hash) = snapshot.ok_or(Error::Missing)?;
    if source_id != s.source_artifact_id {
        return Err(Error::Identity);
    }
    let (sha256, bytes) = protected(
        c,
        &p,
        s.project_id,
        s.source_artifact_id,
        s.snapshot_id,
        "source_text",
    )?;
    if sha256 != snapshot_hash {
        return Err(Error::Identity);
    }
    if let Some(parent) = s.parent {
        if p.revision_no != parent.revision_no || p.revision_id.as_deref() != parent.revision_id {
            return Err(Error::Parent);
        }
        if let Some(parent) = parent.revision_id {
            let kind: Option<String> = c
                .query_row(
                    "SELECT kind FROM fw_migration_history WHERE project_id=?1 AND id=?2",
                    params![s.project_id, parent],
                    |r| r.get(0),
                )
                .optional()?;
            if kind.as_deref() != Some("revision") {
                return Err(Error::Parent);
            }
        }
    }
    if let Some(input) = s.analysis_inputs_artifact_id {
        protected(c, &p, s.project_id, input, s.snapshot_id, "analysis_inputs")?;
    }
    Ok(Source {
        project: p,
        sha256,
        bytes,
    })
}
fn start_of(a: &Attempt) -> Start<'_> {
    Start {
        project_id: &a.project_id,
        snapshot_id: &a.snapshot_id,
        source_artifact_id: &a.source_artifact_id,
        kind: a.kind,
        analysis_inputs_artifact_id: a.analysis_inputs_artifact_id.as_deref(),
        parent: a.expected_revision_no.map(|revision_no| Parent {
            revision_id: a.parent_revision_id.as_deref(),
            revision_no,
        }),
    }
}
fn attempt_row(c: &Connection, p: &str, j: &str) -> Result<Attempt> {
    c.query_row("SELECT project_id,job_id,attempt,generation,process_token,kind,snapshot_id,source_artifact_id,source_sha256,source_bytes,analysis_inputs_artifact_id,parent_revision_id,expected_revision_no,output_slot_id,output_artifact_id,output_format,state,state_version,last_sequence,result_artifact_id,result_sha256,diagnostic_code,diagnostic_stage FROM fw_migration_bootstrap_attempts WHERE project_id=?1 AND job_id=?2 ORDER BY attempt DESC LIMIT 1",params![p,j],|r|Ok(Attempt {project_id:r.get(0)?,job_id:r.get(1)?,attempt:r.get(2)?,generation:r.get(3)?,process_token:r.get(4)?,kind:Kind::parse(&r.get::<_,String>(5)?)?,snapshot_id:r.get(6)?,source_artifact_id:r.get(7)?,source_sha256:r.get(8)?,source_bytes:r.get(9)?,analysis_inputs_artifact_id:r.get(10)?,parent_revision_id:r.get(11)?,expected_revision_no:r.get(12)?,output_slot_id:r.get(13)?,output_artifact_id:r.get(14)?,output_format:r.get(15)?,state:State::parse(&r.get::<_,String>(16)?)?,version:r.get(17)?,last_sequence:r.get(18)?,result_artifact_id:r.get(19)?,result_sha256:r.get(20)?,diagnostic:Diagnostic::row(r)?})).optional()?.ok_or(Error::Missing)
}
fn current(c: &Connection, expected: &Attempt) -> Result<Attempt> {
    id(&expected.project_id)?;
    id(&expected.job_id)?;
    let a = attempt_row(c, &expected.project_id, &expected.job_id)?;
    if a != *expected {
        return Err(Error::Conflict);
    }
    next(a.version)?;
    Ok(a)
}
fn revalidate(c: &Connection, a: &Attempt) -> Result<Source> {
    let s = start_of(a);
    shape(&s)?;
    let source = references(c, &s)?;
    if source.sha256 != a.source_sha256
        || source.bytes != a.source_bytes
        || a.output_format != a.kind.format()
    {
        return Err(Error::Identity);
    }
    Ok(source)
}
struct Allocation {
    job: String,
    process: String,
    slot: String,
    artifact: String,
}
fn allocate(job: Option<&str>) -> Allocation {
    // UUID entropy is acquired before taking the database mutex.
    let uuid = || uuid::Uuid::new_v4().to_string();
    Allocation {
        job: job.map(str::to_owned).unwrap_or_else(uuid),
        process: uuid(),
        slot: uuid(),
        artifact: uuid(),
    }
}
fn insert(
    c: &Connection,
    s: &Start<'_>,
    source: &Source,
    n: u32,
    ids: &Allocation,
) -> Result<Attempt> {
    c.execute("INSERT INTO fw_migration_bootstrap_attempts(project_id,job_id,attempt,generation,process_token,kind,snapshot_id,source_artifact_id,source_sha256,source_bytes,analysis_inputs_artifact_id,parent_revision_id,expected_revision_no,output_slot_id,output_artifact_id,output_format) VALUES (?1,?2,?3,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",params![s.project_id,ids.job,n,ids.process,s.kind.name(),s.snapshot_id,s.source_artifact_id,source.sha256,source.bytes,s.analysis_inputs_artifact_id,s.parent.and_then(|p|p.revision_id),s.parent.map(|p|p.revision_no),ids.slot,ids.artifact,s.kind.format()])?;
    attempt_row(c, s.project_id, &ids.job)
}
fn output_row(c: &Connection, p: &str, j: &str, n: u32) -> Result<Output> {
    c.query_row("SELECT slot_id,artifact_id,format,plaintext_bytes,plaintext_sha256 FROM fw_migration_bootstrap_outputs WHERE project_id=?1 AND job_id=?2 AND attempt=?3",params![p,j,n],|r|Ok(Output {slot_id:r.get(0)?,artifact_id:r.get(1)?,format:r.get(2)?,plaintext_bytes:r.get(3)?,plaintext_sha256:r.get(4)?})).optional()?.ok_or(Error::Missing)
}
#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}
impl Store {
    pub fn new(conn: Arc<Mutex<Connection>>) -> Result<Self> {
        if !conn
            .lock()
            .pragma_query_value(None, "foreign_keys", |r| r.get::<_, bool>(0))?
        {
            return Err(Error::Input);
        }
        Ok(Self { conn })
    }
    pub fn start_bootstrap(&self, s: &Start<'_>) -> Result<Attempt> {
        shape(s)?;
        let ids = allocate(None);
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let source = references(&tx, s)?;
        let a = insert(&tx, s, &source, 1, &ids)?;
        tx.commit()?;
        Ok(a)
    }
    pub fn get(&self, p: &str, j: &str) -> Result<Attempt> {
        id(p)?;
        id(j)?;
        attempt_row(&self.conn.lock(), p, j)
    }
    #[allow(
        dead_code,
        reason = "Retained explicit CAS retry API; no automatic replay"
    )]
    pub fn retry(&self, expected: &Attempt) -> Result<Attempt> {
        id(&expected.project_id)?;
        id(&expected.job_id)?;
        let ids = allocate(Some(&expected.job_id));
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let a = current(&tx, expected)?;
        if !matches!(
            a.state,
            State::Failed | State::Cancelled | State::Interrupted
        ) {
            return Err(Error::State);
        }
        let source = revalidate(&tx, &a)?;
        // ponytail: generation equals attempt; separate only for reviewed same-attempt reattachment.
        let result = insert(&tx, &start_of(&a), &source, next(a.attempt)?, &ids)?;
        tx.commit()?;
        Ok(result)
    }
    /// Bind the native slot and reserve its artifact in one short transaction BEFORE caller I/O.
    pub fn admit_output(&self, expected: &Attempt, claim: &OutputClaim<'_>) -> Result<Attempt> {
        hash(claim.plaintext_sha256)?;
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let a = current(&tx, expected)?;
        if a.state != State::Running {
            return Err(Error::State);
        }
        let source = revalidate(&tx, &a)?;
        if claim.project_id != a.project_id
            || claim.snapshot_id != a.snapshot_id
            || claim.job_id != a.job_id
            || claim.attempt != a.attempt
            || claim.generation != a.generation
            || claim.process_token != a.process_token
            || claim.slot_id != a.output_slot_id
            || claim.format != a.output_format
        {
            return Err(Error::Identity);
        }
        if claim.sequence != next(a.last_sequence)? {
            return Err(Error::Identity);
        }
        let ctx = artifact::Context::new(
            &a.project_id,
            "snapshot",
            &a.snapshot_id,
            &a.output_artifact_id,
            &a.output_format,
            1,
        )
        .map_err(|_| Error::Identity)?;
        files::checked_envelope_len(&ctx, claim.plaintext_bytes).map_err(|_| Error::Bounds)?;
        reserve_artifact_on(
            &tx,
            &ArtifactSpec {
                project_id: &a.project_id,
                id: &a.output_artifact_id,
                owner_id: &a.snapshot_id,
                owner_kind: Owner::Snapshot,
                format: &a.output_format,
                format_version: 1,
                envelope_id: &source.project.envelope_id,
                key_version: source.project.key_version,
                plaintext_bytes: claim.plaintext_bytes,
                plaintext_sha256: claim.plaintext_sha256,
            },
            None,
        )
        .map_err(|_| Error::Metadata)?;
        tx.execute("INSERT INTO fw_migration_bootstrap_outputs(slot_id,project_id,job_id,attempt,artifact_id,format,plaintext_bytes,plaintext_sha256,worker_sequence) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",params![a.output_slot_id,a.project_id,a.job_id,a.attempt,a.output_artifact_id,a.output_format,claim.plaintext_bytes,claim.plaintext_sha256,claim.sequence])?;
        changed(tx.execute("UPDATE fw_migration_bootstrap_attempts SET state='publishing',state_version=state_version+1,last_sequence=?5,updated_at=unixepoch() WHERE project_id=?1 AND job_id=?2 AND attempt=?3 AND state_version=?4 AND state='running'",params![a.project_id,a.job_id,a.attempt,a.version,claim.sequence])?)?;
        let result = attempt_row(&tx, &a.project_id, &a.job_id)?;
        tx.commit()?;
        Ok(result)
    }
    /// Native caller must first verify real Service bytes AND role body/process/completion.
    /// Metadata checks here are not transferable proof of blob existence, body or issuer.
    /// Legacy metadata-only API: Finished without a cleanup observation leaves cleanup UNKNOWN.
    #[allow(
        dead_code,
        reason = "Retained explicit output-finalization API for standalone callers"
    )]
    pub fn finish_output(
        &self,
        expected: &Attempt,
        artifact_id: &str,
        sha256: &str,
        completed_sequence: u32,
    ) -> Result<Attempt> {
        id(artifact_id)?;
        hash(sha256)?;
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let result =
            Self::finish_output_on(&tx, expected, artifact_id, sha256, completed_sequence)?;
        tx.commit()?;
        Ok(result)
    }
    // Shared validation/CAS; caller owns the one transaction and no I/O or key callback occurs here.
    fn finish_output_on(
        tx: &Connection,
        expected: &Attempt,
        artifact_id: &str,
        sha256: &str,
        completed_sequence: u32,
    ) -> Result<Attempt> {
        let a = current(tx, expected)?;
        if a.state != State::Publishing {
            return Err(Error::State);
        }
        if completed_sequence != next(a.last_sequence)? {
            return Err(Error::Identity);
        }
        let source = revalidate(tx, &a)?;
        let binding = output_row(tx, &a.project_id, &a.job_id, a.attempt)?;
        if artifact_id != a.output_artifact_id
            || binding.artifact_id != artifact_id
            || binding.slot_id != a.output_slot_id
            || binding.format != a.output_format
            || binding.plaintext_sha256 != sha256
        {
            return Err(Error::Identity);
        }
        let (actual_hash, actual_bytes) = protected(
            tx,
            &source.project,
            &a.project_id,
            artifact_id,
            &a.snapshot_id,
            &a.output_format,
        )?;
        if actual_hash != sha256 || actual_bytes != binding.plaintext_bytes {
            return Err(Error::Identity);
        }
        changed(tx.execute("UPDATE fw_migration_bootstrap_attempts SET state='finished',state_version=state_version+1,last_sequence=?7,result_artifact_id=?5,result_sha256=?6,updated_at=unixepoch() WHERE project_id=?1 AND job_id=?2 AND attempt=?3 AND state_version=?4 AND state='publishing'",params![a.project_id,a.job_id,a.attempt,a.version,artifact_id,sha256,completed_sequence])?)?;
        attempt_row(tx, &a.project_id, &a.job_id)
    }
    /// Same result validation as finish_output, atomically retaining native cleanup facts.
    /// Caller must supply actual owned-controller facts, not worker claims or inferred IDs.
    /// Leader reaping is required; every signal outcome still carries an unconfirmed warning.
    pub fn finish_output_observed(
        &self,
        expected: &Attempt,
        artifact_id: &str,
        sha256: &str,
        completed_sequence: u32,
        observation: CleanupObservation,
    ) -> Result<Attempt> {
        id(artifact_id)?;
        hash(sha256)?;
        if !observation.leader_reaped {
            return Err(Error::State);
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let result =
            Self::finish_output_on(&tx, expected, artifact_id, sha256, completed_sequence)?;
        tx.execute("INSERT INTO fw_migration_bootstrap_cleanup(project_id,job_id,attempt,leader_reaped,group_signal) VALUES (?1,?2,?3,?4,?5)",params![result.project_id,result.job_id,result.attempt,observation.leader_reaped,observation.group_signal.name()])?;
        tx.commit()?;
        Ok(result)
    }
    /// Exact retained attempt, not latest attempt. None means UNKNOWN, never verified cleanup.
    pub fn cleanup_observation(
        &self,
        p: &str,
        j: &str,
        n: u32,
    ) -> Result<Option<CleanupObservation>> {
        id(p)?;
        id(j)?;
        if n == 0 || n > MAX {
            return Err(Error::Input);
        }
        Ok(self.conn.lock().query_row("SELECT leader_reaped,group_signal FROM fw_migration_bootstrap_cleanup WHERE project_id=?1 AND job_id=?2 AND attempt=?3",params![p,j,n],|r|Ok(CleanupObservation {leader_reaped:r.get(0)?,group_signal:GroupSignal::parse(&r.get::<_,String>(1)?)?})).optional()?)
    }
    #[allow(
        dead_code,
        reason = "Retained explicit stop API; production uses diagnostic stop"
    )]
    pub fn stop(&self, expected: &Attempt, state: State) -> Result<Attempt> {
        self.stop_with_diagnostic(expected, state, None)
    }
    /// Diagnostic and terminal state share the exact identity/version CAS and transaction.
    pub fn stop_with_diagnostic(
        &self,
        expected: &Attempt,
        state: State,
        diagnostic: Option<Diagnostic>,
    ) -> Result<Attempt> {
        if !matches!(state, State::Failed | State::Cancelled | State::Interrupted) {
            return Err(Error::Input);
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let a = current(&tx, expected)?;
        if !matches!(a.state, State::Running | State::Publishing) {
            return Err(Error::State);
        }
        changed(tx.execute("UPDATE fw_migration_bootstrap_attempts SET state=?5,diagnostic_code=?6,diagnostic_stage=?7,state_version=state_version+1,updated_at=unixepoch() WHERE project_id=?1 AND job_id=?2 AND attempt=?3 AND state_version=?4 AND state IN ('running','publishing')",params![a.project_id,a.job_id,a.attempt,a.version,state.name(),diagnostic.map(|d| d.code.name()),diagnostic.map(|d| d.stage.name())])?)?;
        let result = attempt_row(&tx, &a.project_id, &a.job_id)?;
        tx.commit()?;
        Ok(result)
    }
    /// Bounded metadata recovery page; no automatic restart, process cleanup or replay.
    #[allow(
        dead_code,
        reason = "Retained read-only recovery enumeration; no automatic replay"
    )]
    pub fn incomplete(&self, p: &str, after: Option<&str>) -> Result<Vec<Attempt>> {
        id(p)?;
        if let Some(v) = after {
            id(v)?;
        }
        let conn = self.conn.lock();
        project(&conn, p)?;
        let mut stmt=conn.prepare("SELECT a.job_id FROM fw_migration_bootstrap_attempts a WHERE a.project_id=?1 AND (?2 IS NULL OR a.job_id>?2) AND a.state IN ('running','publishing','interrupted') AND a.attempt=(SELECT max(b.attempt) FROM fw_migration_bootstrap_attempts b WHERE b.project_id=a.project_id AND b.job_id=a.job_id) ORDER BY a.job_id LIMIT 128")?;
        let ids = stmt
            .query_map(params![p, after], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        ids.iter().map(|j| attempt_row(&conn, p, j)).collect()
    }
    pub fn output(&self, p: &str, j: &str, n: u32) -> Result<Output> {
        id(p)?;
        id(j)?;
        if n == 0 || n > MAX {
            return Err(Error::Input);
        }
        output_row(&self.conn.lock(), p, j, n)
    }
    /// ALL attempt/output references remain retained; even zero active is not erase permission.
    #[allow(
        dead_code,
        reason = "Retained blocker inspection, never automatic deletion authority"
    )]
    pub fn deletion_blockers(&self, p: &str) -> Result<Blockers> {
        id(p)?;
        let conn = self.conn.lock();
        project(&conn, p)?;
        Ok(Blockers {
            active_attempts:conn.query_row("SELECT count(*) FROM fw_migration_bootstrap_attempts WHERE project_id=?1 AND state IN ('running','publishing')",[p],|r|r.get(0))?,
            retained_attempts:conn.query_row("SELECT count(*) FROM fw_migration_bootstrap_attempts WHERE project_id=?1",[p],|r|r.get(0))?,
            output_bindings:conn.query_row("SELECT count(*) FROM fw_migration_bootstrap_outputs WHERE project_id=?1",[p],|r|r.get(0))?,
        })
    }
}
