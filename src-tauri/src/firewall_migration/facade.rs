//! Native application boundary. This module does not register IPC or grant navigation authority.
#[cfg(test)]
#[path = "advice_tests.rs"]
mod advice_tests;
#[cfg(test)]
#[path = "history_tests.rs"]
mod history_tests;
#[cfg(test)]
#[path = "source_evidence_tests.rs"]
mod source_evidence_tests;
#[cfg(test)]
#[path = "source_rows_tests.rs"]
mod source_rows_tests;
use super::{
    access::CallerPolicy,
    response::{self, ResponseBinding, ResponseKey, SealedReply},
};
use super::{
    bootstrap::{self, Kind, State},
    controller::{Controller, Timeouts},
    files,
    intake::{Intake, SelectedSource},
    review_worker::{self, Operation},
    runtime::{self, JobIdentity, Runtime},
    runtime_lease::Lease,
    service::{Publication, Service},
    source_evidence::{self, EvidenceContext},
    store::{Owner, Store},
};
use crate::vault::VaultLock;
use parking_lot::Mutex;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use zeroize::Zeroizing;

/// Pure platform/package readiness shared by capabilities and chooser admission.
pub fn native_ready(package_attested: bool) -> bool {
    cfg!(unix) && package_attested
}

// Read-only source rows, bounded excerpts and advice checks must not wait on a review worker.
fn operation_gate<'a>(
    operation: &str,
    gate: &'a Mutex<()>,
) -> Option<parking_lot::MutexGuard<'a, ()>> {
    (!matches!(
        operation,
        "source_rows" | "recommend_issues" | "source_excerpt"
    ))
    .then(|| gate.lock())
}
pub const LOCKED: &str = "FW_MIGRATION_LOCKED";
pub const STALE: &str = "FW_MIGRATION_STALE";
pub const BUSY: &str = "FW_MIGRATION_BUSY";
pub const RECONCILIATION_REQUIRED: &str = "FW_MIGRATION_RECONCILIATION_REQUIRED";
pub const UNSUPPORTED: &str = "FW_MIGRATION_UNSUPPORTED";
pub const PREVIEW: &str = "FW_MIGRATION_PREVIEW_UNAVAILABLE";
pub const RELOAD_REPORT: &str = "FW_MIGRATION_RELOAD_REPORT";
pub const ADVICE_UNAVAILABLE: &str = "FW_MIGRATION_AI_UNAVAILABLE";
type Business = Result<Value, &'static str>;

#[derive(Debug)]
struct AdviceContext {
    identity: JobIdentity,
    binding: Value, // Native-only digests; never sent to the model.
    findings: Vec<(String, u64, u64, bool)>,
}
impl AdviceContext {
    fn select(&self, id: &JobIdentity, binding: &Value, key: &str) -> Option<Value> {
        if self.identity != *id || self.binding != *binding {
            return None;
        }
        self.findings.iter().find(|row| row.0 == key).map(|row| json!({
            "findingKey":row.0,"diagnosticCount":row.1,"affectedCount":row.2,"blocksMigration":row.3
        }))
    }
}
fn valid_binding(binding: &Value) -> bool {
    binding.as_object().is_some_and(|o| {
        o.len() == 3
            && ["sourceSha256", "contextKey", "assessmentDigest"]
                .iter()
                .all(|k| valid_digest(&binding[*k]))
    })
}
fn advice_from_view(id: &JobIdentity, issues: &Value) -> Option<AdviceContext> {
    if !valid_binding(&issues["binding"]) {
        return None;
    }
    let rows = issues["findings"].as_array()?;
    if rows.len() > 1024 {
        return None;
    }
    let catalog: Value = serde_json::from_str(include_str!(
        "../../../sidecar/src/ccie_sidecar/firewall_migration/issues_catalog.json"
    ))
    .ok()?;
    let mut findings = Vec::new();
    for row in rows {
        let (Some(key), Some(component), Some(code), Some(count), Some(affected), Some(blocks)) = (
            row["key"].as_str(),
            row["component"].as_str(),
            row["code"].as_str(),
            row["diagnosticCount"].as_u64(),
            row["affectedCount"].as_u64(),
            row["blocksMigration"].as_bool(),
        ) else {
            return None;
        };
        if count > 1_000_000 || affected > 1_000_000 {
            return None;
        }
        if key != format!("{component}:{code}") || key.len() > 128 {
            return None;
        }
        // Only exact owned catalog entries, never worker prose or examples.
        if catalog.get(key).is_some() && row["aiAvailable"] == true {
            if findings
                .iter()
                .any(|item: &(String, u64, u64, bool)| item.0 == key)
            {
                return None;
            }
            findings.push((key.into(), count, affected, blocks));
        }
    }
    Some(AdviceContext {
        identity: id.clone(),
        binding: issues["binding"].clone(),
        findings,
    })
}
pub fn valid_advice_answer(value: &Value) -> bool {
    let Some(o) = value.as_object() else {
        return false;
    };
    if o.len() != 3 {
        return false;
    }
    let text = |v: &Value, limit: usize| {
        v.as_str()
            .is_some_and(|s| !s.trim().is_empty() && s.chars().count() <= limit)
    };
    let list = |v: &Value, minimum: usize| {
        v.as_array()
            .is_some_and(|a| (minimum..=6).contains(&a.len()) && a.iter().all(|x| text(x, 512)))
    };
    text(&value["recommendation"], 2400)
        && list(&value["validation"], 1)
        && list(&value["cautions"], 0)
}

// Metadata only: opening a listed result still goes through finished()/source_rows vault checks.
const COMPLETED_ANALYSES_QUERY: &str = "
SELECT b.project_id,b.snapshot_id,b.job_id,b.attempt,b.generation,b.updated_at
FROM fw_migration_bootstrap_attempts b
JOIN fw_migration_projects p ON p.id=b.project_id
JOIN fw_migration_history h ON h.project_id=b.project_id AND h.id=b.snapshot_id AND h.kind='snapshot'
JOIN fw_migration_artifacts s ON s.project_id=p.id AND s.id=h.artifact_id
JOIN fw_migration_artifacts r ON r.project_id=p.id AND r.id=b.result_artifact_id
JOIN fw_migration_bootstrap_outputs o ON o.project_id=b.project_id AND o.job_id=b.job_id AND o.attempt=b.attempt AND o.slot_id=b.output_slot_id
WHERE p.state='active' AND b.kind='analyze' AND b.state='finished'
 AND b.output_format='source_assessment' AND r.id=b.output_artifact_id
 AND o.artifact_id=r.id AND o.format=b.output_format AND o.plaintext_sha256=r.plaintext_sha256 AND o.plaintext_bytes=r.plaintext_bytes
 AND s.state='finished' AND s.format='source_text' AND s.owner_kind='snapshot' AND s.owner_id=h.id
 AND s.envelope_id=p.envelope_id AND s.key_version=p.key_version
 AND s.id=b.source_artifact_id AND s.plaintext_sha256=b.source_sha256 AND s.plaintext_bytes=b.source_bytes
 AND r.state='finished' AND r.format='source_assessment' AND r.format_version=1
 AND r.owner_kind='snapshot' AND r.owner_id=h.id
 AND r.envelope_id=p.envelope_id AND r.key_version=p.key_version AND r.plaintext_sha256=b.result_sha256
 AND NOT EXISTS (SELECT 1 FROM fw_migration_bootstrap_attempts newer
   WHERE newer.project_id=b.project_id AND newer.job_id=b.job_id AND newer.attempt>b.attempt)
ORDER BY b.updated_at DESC,b.rowid DESC LIMIT 1001";
/// Owns the matching native profile lease, existing DB and SAME live VaultLock.
/// No constructor reads a source or starts/reconciles persisted jobs.
pub struct Core {
    db: Arc<Mutex<Connection>>,
    repo: Store,
    boot: bootstrap::Store,
    service: Service,
    intake: Intake,
    runtime: Arc<Runtime>,
    vault: Arc<VaultLock>,
    python: PathBuf,
    cancel: Arc<AtomicBool>,
    // ponytail: one application operation at a time; per-project gates only if throughput matters.
    gate: Mutex<()>,
    timeouts: Timeouts,
    last_started: Mutex<Option<JobIdentity>>,
    last_advice_context: Mutex<Option<AdviceContext>>,
    last_evidence_context: Mutex<Option<EvidenceContext>>,
}
impl Core {
    /// NATIVE ONLY: caller must attest binary, venv/package and ancestor ownership.
    /// A path/executable check alone is NOT package attestation. Keep the venv launcher path.
    pub fn new_attested(
        db: Arc<Mutex<Connection>>,
        vault: Arc<VaultLock>,
        python: PathBuf,
    ) -> Result<Self, &'static str> {
        if !cfg!(unix) {
            return Err(UNSUPPORTED);
        }
        let path = {
            let c = db.lock();
            PathBuf::from(c.path().ok_or(UNAVAILABLE)?)
        };
        let canonical = path.canonicalize().map_err(|_| UNAVAILABLE)?;
        let parent = canonical.parent().ok_or(UNAVAILABLE)?;
        let root = parent.join("firewall-migration");
        let lease = Arc::new(Lease::acquire(&canonical).map_err(|e| match e {
            super::runtime_lease::LeaseError::Busy => BUSY,
            _ => UNAVAILABLE,
        })?);
        private_root(&root)?;
        // Keep the existing profile untouched; files::Store requires a private immediate parent.
        let blob_root = root.join("artifacts");
        let repo = Store::new(db.clone()).map_err(|_| UNAVAILABLE)?;
        let boot = bootstrap::Store::new(db.clone()).map_err(|_| UNAVAILABLE)?;
        let service = Service::new(
            repo.clone(),
            files::Store::new(&blob_root).map_err(|_| UNAVAILABLE)?,
            vault.clone(),
        );
        let intake = Intake::new(
            db.clone(),
            files::Store::new(&blob_root).map_err(|_| UNAVAILABLE)?,
            vault.clone(),
            lease.clone(),
        )
        .map_err(|_| UNAVAILABLE)?;
        let runtime = Arc::new(
            Runtime::new(
                db.clone(),
                files::Store::new(&blob_root).map_err(|_| UNAVAILABLE)?,
                vault.clone(),
                Controller::new(python.clone()).map_err(|_| UNAVAILABLE)?,
                lease,
            )
            .map_err(|_| UNAVAILABLE)?,
        );
        Ok(Self {
            db,
            repo,
            boot,
            service,
            intake,
            runtime,
            vault,
            python,
            cancel: Arc::new(AtomicBool::new(false)),
            gate: Mutex::new(()),
            timeouts: Timeouts {
                startup: Duration::from_secs(10),
                overall: Duration::from_secs(120),
            },
            last_started: Mutex::new(None),
            last_advice_context: Mutex::new(None),
            last_evidence_context: Mutex::new(None),
        })
    }
    pub fn shutdown(&self) {
        self.cancel.store(true, Ordering::Release);
        *self.last_advice_context.lock() = None;
        *self.last_evidence_context.lock() = None;
        let _ = self.runtime.shutdown();
    }
    pub fn call(&self, operation: &str, payload: &Value) -> Business {
        let _gate = operation_gate(operation, &self.gate);
        if self.cancel.load(Ordering::Acquire) {
            return Err(UNAVAILABLE);
        }
        validate_payload(operation, payload)?;
        match operation {
            "create_vault" | "unlock" => Err("FW_MIGRATION_USE_VAULT_SETTINGS"),
            "list_projects" => self.list_projects(),
            "start" => self.start(payload),
            "status" => self.status(&identity(&payload["identity"])?),
            "cancel" => {
                let id = identity(&payload["identity"])?;
                let requested = match self.runtime.cancel(&id) {
                    Ok(_) => true,
                    Err(runtime::Error::NotOwned) => false,
                    Err(e) => return Err(runtime_error(e)),
                };
                Ok(json!({"identity":identity_json(&id),"cancellationRequested":requested}))
            }
            "review" => self.review(&identity(&payload["identity"])?),
            "source_rows" => self.source_rows(payload),
            "recommend_issues" => self.recommend_issues(payload),
            "source_excerpt" => self.source_excerpt(payload),
            "reassess" => self.reassess(payload),
            _ => Err(UNAVAILABLE),
        }
    }
    pub fn import_native_selection(
        &self,
        envelope: &str,
        selected: Option<SelectedSource>,
    ) -> Business {
        let _gate = self.gate.lock();
        if self.cancel.load(Ordering::Acquire) {
            return Err(UNAVAILABLE);
        }
        if selected.is_some() && !self.vault.is_unlocked(envelope) {
            return Err(LOCKED);
        }
        let receipt = self
            .intake
            .import(selected, envelope, &self.cancel)
            .map_err(|e| match e {
                super::intake::Error::Locked => LOCKED,
                super::intake::Error::TooLarge => "FW_MIGRATION_SOURCE_TOO_LARGE",
                _ => UNAVAILABLE,
            })?;
        match receipt {
            None => Ok(json!({"dismissed":true})),
            Some(r) => Ok(
                json!({"dismissed":false,"projectId":r.project_id(),"snapshotId":r.snapshot_id(),"sourceSha256":r.sha256(),"sourceByteLength":r.byte_length()}),
            ),
        }
    }
    fn list_projects(&self) -> Business {
        let db = self.db.lock();
        let mut stmt=db.prepare("SELECT p.id,h.id,a.plaintext_sha256,a.plaintext_bytes,p.envelope_id FROM fw_migration_projects p JOIN fw_migration_history h ON h.project_id=p.id AND h.kind='snapshot' JOIN fw_migration_artifacts a ON a.project_id=p.id AND a.id=h.artifact_id WHERE p.state='active' AND a.state='finished' AND a.format='source_text' AND a.owner_kind='snapshot' AND a.owner_id=h.id AND a.envelope_id=p.envelope_id AND a.key_version=p.key_version ORDER BY p.id,h.id LIMIT 257").map_err(|_|UNAVAILABLE)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, u64>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .map_err(|_| UNAVAILABLE)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| UNAVAILABLE)?;
        if rows.len() > 256 {
            return Err(PREVIEW);
        }
        let mut projects = Vec::with_capacity(rows.len());
        for (project, snapshot, sha, len, envelope) in rows {
            let mut row = json!({"projectId":project,"snapshotId":snapshot,"sourceSha256":sha,"sourceByteLength":len,"envelopeId":envelope});
            use rusqlite::OptionalExtension;
            let last=db.query_row("SELECT job_id,attempt,generation FROM fw_migration_bootstrap_attempts WHERE project_id=?1 AND snapshot_id=?2 ORDER BY rowid DESC LIMIT 1",rusqlite::params![project,snapshot],|r|Ok(JobIdentity{project_id:project.clone(),job_id:r.get(0)?,attempt:r.get(1)?,generation:r.get(2)?})).optional().map_err(|_|UNAVAILABLE)?;
            if let Some(id) = last {
                row["lastJob"] = identity_json(&id);
            }
            projects.push(row);
        }
        let mut history = db
            .prepare(COMPLETED_ANALYSES_QUERY)
            .map_err(|_| UNAVAILABLE)?;
        let mut analyses = history.query_map([], |r| {
            let identity = JobIdentity { project_id: r.get(0)?, job_id: r.get(2)?, attempt: r.get(3)?, generation: r.get(4)? };
            Ok(json!({"identity":identity_json(&identity),"snapshotId":r.get::<_,String>(1)?,"completedAt":r.get::<_,i64>(5)?}))
        }).map_err(|_| UNAVAILABLE)?.collect::<Result<Vec<_>, _>>().map_err(|_| UNAVAILABLE)?;
        let analyses_truncated = analyses.len() > 1000;
        analyses.truncate(1000);
        Ok(json!({"projects":projects,"analyses":analyses,"analysesTruncated":analyses_truncated}))
    }
    fn project_unlocked(&self, project: &str) -> Result<super::store::Project, &'static str> {
        let p = self.repo.project(project).map_err(|_| STALE)?;
        if p.state != "active" {
            return Err(STALE);
        }
        if !self.vault.is_unlocked(&p.envelope_id) {
            return Err(LOCKED);
        }
        Ok(p)
    }
    fn source(
        &self,
        project: &str,
        snapshot: &str,
    ) -> Result<super::store::ArtifactMetadata, &'static str> {
        let p = self.project_unlocked(project)?;
        let h = self.repo.history(project, snapshot).map_err(|_| STALE)?;
        let a = self
            .repo
            .artifact(project, &h.artifact_id)
            .map_err(|_| STALE)?;
        if h.kind != "snapshot"
            || a.owner_kind != "snapshot"
            || a.owner_id != snapshot
            || a.format != "source_text"
            || a.state != "finished"
            || a.envelope_id != p.envelope_id
            || a.key_version != p.key_version
            || a.plaintext_sha256 != h.content_sha256
        {
            return Err(STALE);
        }
        if a.plaintext_bytes > 16 * 1024 * 1024 {
            return Err(PREVIEW);
        }
        Ok(a)
    }
    fn start(&self, p: &Value) -> Business {
        let project = id_field(p, "projectId")?;
        let snapshot = id_field(p, "snapshotId")?;
        let source = self.source(project, snapshot)?;
        self.ensure_capacity()?;
        let kind = match p["kind"].as_str() {
            Some("discover") => Kind::Discover,
            Some("analyze") => Kind::Analyze,
            _ => return Err(INVALID),
        };
        let inputs = if kind == Kind::Analyze {
            let context = context(&p["context"])?;
            let selected = features(p.get("selected"))?;
            let bind = p
                .get("bindUnwrapped")
                .map(|v| v.as_bool().ok_or(INVALID))
                .transpose()?
                .unwrap_or(false);
            let bytes = self
                .service
                .read(project, &source.id, &self.cancel)
                .map_err(|_| UNAVAILABLE)?;
            let prepared = self.helper(
                Operation::PrepareInitialInputs,
                json!({"context":context,"selected":selected,"bindUnwrapped":bind}),
                &[&bytes],
            )?;
            Some(self.publish_inputs(project, snapshot, &bytes, &prepared)?)
        } else {
            if p.get("context").is_some()
                || p.get("selected").is_some()
                || p.get("bindUnwrapped").is_some()
            {
                return Err(INVALID);
            }
            None
        };
        self.start_bound(project, snapshot, &source.id, kind, inputs.as_deref())
    }
    fn ensure_capacity(&self) -> Result<(), &'static str> {
        if let Some(id) = self.last_started.lock().as_ref() {
            // A terminal metadata row does not free capacity until its owned task has reaped.
            if self.runtime.status(id).map_err(runtime_error)?.owned {
                return Err(BUSY);
            }
        }
        let active:bool=self.db.lock().query_row("SELECT EXISTS(SELECT 1 FROM fw_migration_bootstrap_attempts WHERE state IN ('running','publishing'))",[],|r|r.get(0)).map_err(|_|UNAVAILABLE)?;
        if active {
            // Exclusive lease/absent runtime ownership is not proof an old child stopped.
            // Preserve every attempt/token/history row; reconciliation policy is separate.
            Err(RECONCILIATION_REQUIRED)
        } else {
            Ok(())
        }
    }
    fn start_bound(
        &self,
        project: &str,
        snapshot: &str,
        source: &str,
        kind: Kind,
        inputs: Option<&str>,
    ) -> Business {
        let p = self.project_unlocked(project)?;
        let parent = if kind == Kind::Analyze {
            Some(bootstrap::Parent {
                revision_id: p.current_revision_id.as_deref(),
                revision_no: p.revision_no,
            })
        } else {
            None
        };
        let id = self
            .runtime
            .start(
                &bootstrap::Start {
                    project_id: project,
                    snapshot_id: snapshot,
                    source_artifact_id: source,
                    kind,
                    analysis_inputs_artifact_id: inputs,
                    parent,
                },
                self.timeouts,
            )
            .map_err(runtime_error)?;
        *self.last_started.lock() = Some(id.clone());
        *self.last_advice_context.lock() = None;
        *self.last_evidence_context.lock() = None;
        Ok(json!({"identity":identity_json(&id)}))
    }
    fn publish_inputs(
        &self,
        project: &str,
        snapshot: &str,
        source: &[u8],
        bytes: &[u8],
    ) -> Result<String, &'static str> {
        use sha2::{Digest, Sha256};
        let id = uuid::Uuid::new_v4().simple().to_string();
        let reference = super::analysis_protocol::ArtifactRef {
            artifact_id: id.clone(),
            sha256: hex::encode(Sha256::digest(bytes)),
            byte_length: bytes.len() as u64,
        };
        let source_binding =
            super::analysis_body::SourceBinding::from_source(source).map_err(|_| UNAVAILABLE)?;
        super::analysis_body::AssessmentBinding::from_inputs(bytes, &reference, &source_binding)
            .map_err(|_| UNAVAILABLE)?;
        self.project_unlocked(project)?;
        self.service
            .publish(
                &Publication {
                    project_id: project,
                    artifact_id: &id,
                    owner_kind: Owner::Snapshot,
                    owner_id: snapshot,
                    format: "analysis_inputs",
                    format_version: 1,
                },
                bytes,
                None,
                &self.cancel,
            )
            .map_err(|_| UNAVAILABLE)?;
        let readback = self
            .service
            .read(project, &id, &self.cancel)
            .map_err(|_| UNAVAILABLE)?;
        if readback.as_slice() != bytes {
            return Err(UNAVAILABLE);
        }
        Ok(id)
    }
    fn status(&self, id: &JobIdentity) -> Business {
        let status = self.runtime.status(id).map_err(runtime_error)?;
        let p = self.repo.project(&id.project_id).map_err(|_| STALE)?;
        let state = match status.state {
            State::Running => "running",
            State::Publishing => "publishing",
            State::Finished => "finished",
            State::Failed => "failed",
            State::Interrupted => "interrupted",
            State::Cancelled => "cancelled",
        };
        Ok(
            json!({"identity":identity_json(id),"state":state,"owned":status.owned,"cancellationRequested":status.cancellation_requested,"diagnosticCode":status.diagnostic.map(|d| d.code.name()),"diagnosticStage":status.diagnostic.map(|d| d.stage.name()),"resultAvailable":status.state==State::Finished&&status.result_artifact_id.is_some(),"vaultUnlocked":self.vault.is_unlocked(&p.envelope_id)}),
        )
    }
    fn finished(&self, id: &JobIdentity) -> Result<bootstrap::Attempt, &'static str> {
        let a = self
            .boot
            .get(&id.project_id, &id.job_id)
            .map_err(|_| STALE)?;
        if a.attempt != id.attempt
            || a.generation != id.generation
            || a.state != State::Finished
            || a.result_artifact_id.is_none()
        {
            return Err(STALE);
        }
        self.project_unlocked(&id.project_id)?;
        Ok(a)
    }
    fn helper(
        &self,
        operation: Operation,
        args: Value,
        blobs: &[&[u8]],
    ) -> Result<Zeroizing<Vec<u8>>, &'static str> {
        let received = review_worker::run(
            self.python.clone(),
            operation,
            args,
            blobs,
            self.timeouts,
            self.cancel.clone(),
        )
        .map_err(|e| match e {
            review_worker::Failure::Worker(review_worker::WorkerError::PreviewUnavailable) => {
                PREVIEW
            }
            _ => UNAVAILABLE,
        })?;
        // group_signal is only cleanup-attempt evidence, never process-tree-gone proof.
        let _group_signal = received.group_signal;
        Ok(received.bytes)
    }
    fn reassess(&self, p: &Value) -> Business {
        let id = identity(&p["identity"])?;
        let a = self.finished(&id)?;
        if a.kind != Kind::Analyze {
            return Err(STALE);
        }
        let current:(String,u32,u32)=self.db.lock().query_row("SELECT job_id,attempt,generation FROM fw_migration_bootstrap_attempts WHERE project_id=?1 ORDER BY rowid DESC LIMIT 1",[&a.project_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(|_|STALE)?;
        if current != (id.job_id.clone(), id.attempt, id.generation) {
            return Err(STALE);
        }
        let view = self.review(&id)?;
        if p["baselineBinding"] != view["view"]["questionsView"]["binding"] {
            return Err(STALE);
        }
        if p.get("selected").is_some() == p.get("answerProposals").is_some() {
            return Err(INVALID);
        }
        self.ensure_capacity()?;
        let source_meta = self.source(&a.project_id, &a.snapshot_id)?;
        let source = self
            .service
            .read(&a.project_id, &source_meta.id, &self.cancel)
            .map_err(|_| UNAVAILABLE)?;
        let inputs = self.inputs(&a)?;
        let candidate = if let Some(selected) = p.get("selected") {
            let selected = features(Some(selected))?;
            let protected: Value =
                super::analysis_protocol::strict_body_json(&inputs).map_err(|_| UNAVAILABLE)?;
            let ctx = context(&protected["selected_context"])?;
            // Scope changes deliberately discard prior operator answers; helper rebuilds the interview.
            let bind = protected["component_decisions"]
                .as_object()
                .ok_or(UNAVAILABLE)?
                .values()
                .any(|v| {
                    v["answers"].as_array().is_some_and(|rows| {
                        rows.iter()
                            .any(|r| r["answer"]["type"] == "unscoped_binding")
                    })
                });
            self.helper(
                Operation::PrepareInitialInputs,
                json!({"context":ctx,"selected":selected,"bindUnwrapped":bind}),
                &[&source],
            )?
        } else {
            let proposals = p["answerProposals"].as_array().ok_or(INVALID)?;
            let bytes = Zeroizing::new(serde_json::to_vec(proposals).map_err(|_| INVALID)?);
            if bytes.len() > 1024 * 1024 {
                return Err(INVALID);
            }
            let assessment_id = a.result_artifact_id.as_deref().ok_or(STALE)?;
            let metadata = self
                .repo
                .artifact(&a.project_id, assessment_id)
                .map_err(|_| STALE)?;
            if metadata.plaintext_bytes > super::review_worker::ASSESSMENT as u64 {
                return Err(PREVIEW);
            }
            let assessment = self
                .service
                .read(
                    &a.project_id,
                    a.result_artifact_id.as_deref().ok_or(STALE)?,
                    &self.cancel,
                )
                .map_err(|_| UNAVAILABLE)?;
            self.helper(
                Operation::EncodeCandidate,
                json!({}),
                &[&source, &assessment, &inputs, &bytes],
            )?
        };
        // The facade operation gate still covers baseline check -> helper -> publish -> exactly one start.
        self.finished(&id)?;
        let new_id = self.publish_inputs(&a.project_id, &a.snapshot_id, &source, &candidate)?;
        self.start_bound(
            &a.project_id,
            &a.snapshot_id,
            &source_meta.id,
            Kind::Analyze,
            Some(&new_id),
        )
    }
    fn inputs(&self, a: &bootstrap::Attempt) -> Result<Zeroizing<Vec<u8>>, &'static str> {
        let id = a.analysis_inputs_artifact_id.as_deref().ok_or(STALE)?;
        let p = self.project_unlocked(&a.project_id)?;
        let m = self.repo.artifact(&a.project_id, id).map_err(|_| STALE)?;
        if m.owner_kind != "snapshot"
            || m.owner_id != a.snapshot_id
            || m.format != "analysis_inputs"
            || m.envelope_id != p.envelope_id
            || m.key_version != p.key_version
            || m.state != "finished"
        {
            return Err(STALE);
        }
        if m.plaintext_bytes > 16 * 1024 * 1024 {
            return Err(PREVIEW);
        }
        self.service
            .read(&a.project_id, id, &self.cancel)
            .map_err(|_| UNAVAILABLE)
    }
    fn source_rows(&self, p: &Value) -> Business {
        use sha2::{Digest, Sha256};
        let id = identity(&p["identity"])?;
        let a = self.finished(&id)?;
        if a.kind != Kind::Analyze {
            return Err(STALE);
        }
        let source_meta = self.source(&a.project_id, &a.snapshot_id)?;
        if source_meta.id != a.source_artifact_id
            || source_meta.plaintext_sha256 != a.source_sha256
            || source_meta.plaintext_bytes != a.source_bytes
        {
            return Err(STALE);
        }
        let result_id = a.result_artifact_id.as_deref().ok_or(STALE)?;
        let output = self
            .boot
            .output(&a.project_id, &a.job_id, a.attempt)
            .map_err(|_| STALE)?;
        let result = self
            .repo
            .artifact(&a.project_id, result_id)
            .map_err(|_| STALE)?;
        let project = self.project_unlocked(&a.project_id)?;
        if a.output_artifact_id != result_id
            || output.artifact_id != result_id
            || output.slot_id != a.output_slot_id
            || output.format != "source_assessment"
            || a.output_format != "source_assessment"
            || result.format != "source_assessment"
            || result.format_version != 1
            || result.state != "finished"
            || result.owner_kind != "snapshot"
            || result.owner_id != a.snapshot_id
            || result.envelope_id != project.envelope_id
            || result.key_version != project.key_version
            || result.plaintext_bytes > review_worker::ASSESSMENT as u64
            || result.plaintext_bytes != output.plaintext_bytes
            || result.plaintext_sha256 != output.plaintext_sha256
            || a.result_sha256.as_deref() != Some(&result.plaintext_sha256)
            || !valid_digest(&json!(result.plaintext_sha256))
        {
            return Err(STALE);
        }
        // The finished assessment's canonical plaintext SHA is its questionsView assessmentDigest.
        // Do not decrypt or revalidate its potentially 128 MiB body to page source declarations.
        let source = self
            .service
            .read(&a.project_id, &source_meta.id, &self.cancel)
            .map_err(|_| UNAVAILABLE)?;
        let inputs = self.inputs(&a)?;
        let inputs_id = a.analysis_inputs_artifact_id.as_deref().ok_or(STALE)?;
        let inputs_meta = self
            .repo
            .artifact(&a.project_id, inputs_id)
            .map_err(|_| STALE)?;
        if inputs_meta.plaintext_bytes != inputs.len() as u64
            || inputs_meta.plaintext_sha256 != format!("{:x}", Sha256::digest(&*inputs))
            || source_meta.plaintext_sha256 != format!("{:x}", Sha256::digest(&*source))
        {
            return Err(STALE);
        }
        let reference = super::analysis_protocol::ArtifactRef {
            artifact_id: inputs_id.into(),
            sha256: inputs_meta.plaintext_sha256.clone(),
            byte_length: inputs_meta.plaintext_bytes,
        };
        let source_binding =
            super::analysis_body::SourceBinding::from_source(&source).map_err(|_| STALE)?;
        super::analysis_body::AssessmentBinding::from_inputs(&inputs, &reference, &source_binding)
            .map_err(|_| STALE)?;
        let document: Value =
            super::analysis_protocol::strict_body_json(&inputs).map_err(|_| STALE)?;
        if document["version"] != 3 {
            return Err(STALE);
        }
        let context = serde_json::to_vec(&document["selected_context"]).map_err(|_| STALE)?;
        let binding = json!({
            "sourceSha256":source_meta.plaintext_sha256,
            "contextKey":format!("{:x}", Sha256::digest(&context)),
            "assessmentDigest":result.plaintext_sha256,
        });
        if !p["binding"].is_null() && p["binding"] != binding {
            return Err(STALE);
        }
        let bytes = self.helper(
            Operation::SourceRows,
            json!({
                "binding":binding,"category":p["category"],"offset":p["offset"],
                "limit":p["limit"],"query":p["query"]
            }),
            &[&source, &inputs],
        )?;
        if self.finished(&id)? != a
            || self.source(&a.project_id, &a.snapshot_id)? != source_meta
            || self
                .repo
                .artifact(&a.project_id, result_id)
                .map_err(|_| STALE)?
                != result
            || self
                .repo
                .artifact(&a.project_id, inputs_id)
                .map_err(|_| STALE)?
                != inputs_meta
        {
            return Err(STALE);
        }
        let output_after = self
            .boot
            .output(&a.project_id, &a.job_id, a.attempt)
            .map_err(|_| STALE)?;
        if output_after.artifact_id != output.artifact_id
            || output_after.format != output.format
            || output_after.plaintext_bytes != output.plaintext_bytes
            || output_after.plaintext_sha256 != output.plaintext_sha256
        {
            return Err(STALE);
        }
        if bytes.len() > 2 * 1024 * 1024 {
            return Err(PREVIEW);
        }
        let view: Value =
            super::analysis_protocol::strict_body_json(&bytes).map_err(|_| PREVIEW)?;
        if !valid_source_rows(&view, &binding, p) {
            return Err(PREVIEW);
        }
        Ok(view)
    }
    fn review(&self, id: &JobIdentity) -> Business {
        let a = self.finished(id)?;
        let source = self.source(&a.project_id, &a.snapshot_id)?;
        if source.id != a.source_artifact_id
            || source.plaintext_sha256 != a.source_sha256
            || source.plaintext_bytes != a.source_bytes
        {
            return Err(STALE);
        }
        let result_id = a.result_artifact_id.as_deref().ok_or(STALE)?;
        let output = self
            .boot
            .output(&a.project_id, &a.job_id, a.attempt)
            .map_err(|_| STALE)?;
        let metadata = self
            .repo
            .artifact(&a.project_id, result_id)
            .map_err(|_| STALE)?;
        let project = self.project_unlocked(&a.project_id)?;
        if output.artifact_id != result_id
            || a.output_artifact_id != result_id
            || output.format != a.output_format
            || metadata.format != a.output_format
            || metadata.envelope_id != project.envelope_id
            || metadata.key_version != project.key_version
            || metadata.owner_kind != "snapshot"
            || metadata.owner_id != a.snapshot_id
            || metadata.plaintext_bytes != output.plaintext_bytes
            || metadata.plaintext_sha256 != output.plaintext_sha256
            || a.result_sha256.as_deref() != Some(&metadata.plaintext_sha256)
        {
            return Err(STALE);
        }
        let cap = match a.kind {
            Kind::Analyze => super::review_worker::ASSESSMENT as u64,
            Kind::Discover => 16 * 1024 * 1024,
        };
        if metadata.plaintext_bytes > cap {
            return Err(PREVIEW);
        }
        let result = self
            .service
            .read(&a.project_id, result_id, &self.cancel)
            .map_err(|_| UNAVAILABLE)?;
        let view = match a.kind {
            Kind::Discover => {
                let source = self
                    .service
                    .read(&a.project_id, &source.id, &self.cancel)
                    .map_err(|_| UNAVAILABLE)?;
                self.helper(
                    Operation::Discovery,
                    json!({"kind":"discovery"}),
                    &[&source, &result],
                )?
            }
            Kind::Analyze => {
                let inputs = self.inputs(&a)?;
                self.helper(
                    Operation::Assessment,
                    json!({"kind":"assessment"}),
                    &[&result, &inputs],
                )?
            }
        };
        let view: Value = serde_json::from_slice(&view).map_err(|_| PREVIEW)?;
        let output_after = self
            .boot
            .output(&a.project_id, &a.job_id, a.attempt)
            .map_err(|_| STALE)?;
        if self.finished(id)? != a
            || self.source(&a.project_id, &a.snapshot_id)? != source
            || self
                .repo
                .artifact(&a.project_id, result_id)
                .map_err(|_| STALE)?
                != metadata
            || output_after.slot_id != output.slot_id
            || output_after.artifact_id != output.artifact_id
            || output_after.format != output.format
            || output_after.plaintext_bytes != output.plaintext_bytes
            || output_after.plaintext_sha256 != output.plaintext_sha256
        {
            return Err(STALE);
        }
        let advice = if a.kind == Kind::Analyze {
            let binding = &view["questionsView"]["binding"];
            let issues = &view["issuesView"];
            if !valid_binding(binding)
                || binding != &issues["binding"]
                || binding["sourceSha256"] != source.plaintext_sha256
                || binding["assessmentDigest"] != metadata.plaintext_sha256
            {
                None
            } else {
                advice_from_view(id, issues)
            }
        } else {
            None
        };
        let evidence = if a.kind == Kind::Analyze
            && valid_binding(&view["issuesView"]["binding"])
            && view["issuesView"]["binding"] == view["questionsView"]["binding"]
            && view["issuesView"]["binding"]["sourceSha256"] == source.plaintext_sha256
            && view["issuesView"]["binding"]["assessmentDigest"] == metadata.plaintext_sha256
        {
            EvidenceContext::from_view(id, &view["issuesView"])
        } else {
            None
        };
        *self.last_evidence_context.lock() = evidence;
        *self.last_advice_context.lock() = advice;
        Ok(
            json!({"kind":match a.kind {Kind::Discover=>"discovery",Kind::Analyze=>"assessment"},"view":view}),
        )
    }
    fn source_excerpt(&self, payload: &Value) -> Business {
        use sha2::{Digest, Sha256};
        let id = identity(&payload["identity"])?;
        let binding = &payload["binding"];
        let key = payload["findingKey"].as_str().ok_or(INVALID)?;
        let index = payload["exampleIndex"].as_u64().ok_or(INVALID)? as usize;
        let offset = payload["offsetLine"].as_u64().ok_or(INVALID)?;
        let preserve_lock = |e| if e == LOCKED { LOCKED } else { RELOAD_REPORT };
        let a = self.finished(&id).map_err(preserve_lock)?;
        if a.kind != Kind::Analyze {
            return Err(RELOAD_REPORT);
        }
        let (start, end) = self
            .last_evidence_context
            .lock()
            .as_ref()
            .and_then(|cache| cache.select(&id, binding, key, index))
            .ok_or(RELOAD_REPORT)?;
        if offset > end - start {
            return Err(PREVIEW);
        }
        let source = self
            .source(&a.project_id, &a.snapshot_id)
            .map_err(preserve_lock)?;
        let result_id = a.result_artifact_id.as_deref().ok_or(RELOAD_REPORT)?;
        let result = self
            .repo
            .artifact(&a.project_id, result_id)
            .map_err(|_| RELOAD_REPORT)?;
        let output = self
            .boot
            .output(&a.project_id, &a.job_id, a.attempt)
            .map_err(|_| RELOAD_REPORT)?;
        let inputs_id = a
            .analysis_inputs_artifact_id
            .as_deref()
            .ok_or(RELOAD_REPORT)?;
        let inputs_meta = self
            .repo
            .artifact(&a.project_id, inputs_id)
            .map_err(|_| RELOAD_REPORT)?;
        let inputs = self.inputs(&a).map_err(preserve_lock)?;
        let doc: Value =
            super::analysis_protocol::strict_body_json(&inputs).map_err(|_| RELOAD_REPORT)?;
        let context = serde_json::to_vec(&doc["selected_context"]).map_err(|_| RELOAD_REPORT)?;
        let project = self
            .project_unlocked(&a.project_id)
            .map_err(preserve_lock)?;
        if doc["version"] != 3
            || source.id != a.source_artifact_id
            || source.plaintext_sha256 != a.source_sha256
            || source.plaintext_bytes != a.source_bytes
            || a.output_artifact_id.as_str() != result_id
            || output.artifact_id != result_id
            || output.slot_id != a.output_slot_id
            || a.output_format != "source_assessment"
            || result.format != "source_assessment"
            || result.format_version != 1
            || output.format != "source_assessment"
            || result.state != "finished"
            || result.owner_kind != "snapshot"
            || result.owner_id != a.snapshot_id
            || result.envelope_id != project.envelope_id
            || result.key_version != project.key_version
            || result.plaintext_sha256 != output.plaintext_sha256
            || result.plaintext_bytes != output.plaintext_bytes
            || a.result_sha256.as_deref() != Some(&result.plaintext_sha256)
            || inputs_meta.plaintext_sha256 != format!("{:x}", Sha256::digest(&*inputs))
            || binding["sourceSha256"] != source.plaintext_sha256
            || binding["contextKey"] != format!("{:x}", Sha256::digest(&context))
            || binding["assessmentDigest"] != result.plaintext_sha256
        {
            return Err(RELOAD_REPORT);
        }
        // Service decrypts and verifies source metadata, AEAD envelope, exact bytes and SHA.
        let plaintext = self
            .service
            .read(&a.project_id, &source.id, &self.cancel)
            .map_err(|_| RELOAD_REPORT)?;
        let text = std::str::from_utf8(&plaintext).map_err(|_| PREVIEW)?;
        let page = source_evidence::excerpt(text, start, end, offset, binding, key, index)?;
        if self.finished(&id).map_err(preserve_lock)? != a
            || self
                .source(&a.project_id, &a.snapshot_id)
                .map_err(preserve_lock)?
                != source
            || self
                .repo
                .artifact(&a.project_id, result_id)
                .map_err(|_| RELOAD_REPORT)?
                != result
            || self
                .repo
                .artifact(&a.project_id, inputs_id)
                .map_err(|_| RELOAD_REPORT)?
                != inputs_meta
            || self
                .project_unlocked(&a.project_id)
                .map_err(preserve_lock)?
                != project
            || self
                .last_evidence_context
                .lock()
                .as_ref()
                .and_then(|cache| cache.select(&id, binding, key, index))
                != Some((start, end))
        {
            return Err(RELOAD_REPORT);
        }
        let after = self
            .boot
            .output(&a.project_id, &a.job_id, a.attempt)
            .map_err(|_| RELOAD_REPORT)?;
        if after.slot_id != output.slot_id
            || after.artifact_id != output.artifact_id
            || after.format != output.format
            || after.plaintext_bytes != output.plaintext_bytes
            || after.plaintext_sha256 != output.plaintext_sha256
        {
            return Err(RELOAD_REPORT);
        }
        Ok(page)
    }
    fn recommend_issues(&self, payload: &Value) -> Business {
        use sha2::{Digest, Sha256};
        let id = identity(&payload["identity"])?;
        let binding = &payload["binding"];
        let key = payload["findingKey"].as_str().ok_or(INVALID)?;
        let preserve_lock = |e| if e == LOCKED { LOCKED } else { RELOAD_REPORT };
        let a = self.finished(&id).map_err(preserve_lock)?;
        if a.kind != Kind::Analyze {
            return Err(RELOAD_REPORT);
        }
        let source = self
            .source(&a.project_id, &a.snapshot_id)
            .map_err(preserve_lock)?;
        let result_id = a.result_artifact_id.as_deref().ok_or(RELOAD_REPORT)?;
        let result = self
            .repo
            .artifact(&a.project_id, result_id)
            .map_err(|_| RELOAD_REPORT)?;
        let output = self
            .boot
            .output(&a.project_id, &a.job_id, a.attempt)
            .map_err(|_| RELOAD_REPORT)?;
        let inputs = self.inputs(&a).map_err(preserve_lock)?;
        let inputs_id = a
            .analysis_inputs_artifact_id
            .as_deref()
            .ok_or(RELOAD_REPORT)?;
        let inputs_meta = self
            .repo
            .artifact(&a.project_id, inputs_id)
            .map_err(|_| RELOAD_REPORT)?;
        let doc: Value =
            super::analysis_protocol::strict_body_json(&inputs).map_err(|_| RELOAD_REPORT)?;
        let context = serde_json::to_vec(&doc["selected_context"]).map_err(|_| RELOAD_REPORT)?;
        let project = self
            .project_unlocked(&a.project_id)
            .map_err(preserve_lock)?;
        if doc["version"] != 3
            || source.id != a.source_artifact_id
            || source.plaintext_sha256 != a.source_sha256
            || source.plaintext_bytes != a.source_bytes
            || a.output_artifact_id.as_str() != result_id
            || result_id != output.artifact_id
            || output.slot_id != a.output_slot_id
            || result.format != "source_assessment"
            || result.format_version != 1
            || output.format != "source_assessment"
            || result.envelope_id != project.envelope_id
            || result.key_version != project.key_version
            || result.state != "finished"
            || result.owner_kind != "snapshot"
            || result.owner_id != a.snapshot_id
            || result.plaintext_sha256 != output.plaintext_sha256
            || result.plaintext_bytes != output.plaintext_bytes
            || a.result_sha256.as_deref() != Some(&result.plaintext_sha256)
            || inputs_meta.plaintext_sha256 != format!("{:x}", Sha256::digest(&*inputs))
            || binding["sourceSha256"] != source.plaintext_sha256
            || binding["contextKey"] != format!("{:x}", Sha256::digest(context))
            || binding["assessmentDigest"] != result.plaintext_sha256
        {
            return Err(RELOAD_REPORT);
        }
        self.last_advice_context
            .lock()
            .as_ref()
            .and_then(|cache| cache.select(&id, binding, key))
            .ok_or(RELOAD_REPORT)
    }
}
impl Drop for Core {
    fn drop(&mut self) {
        self.shutdown();
    }
}
const FEATURES: &[&str] = &[
    "network_objects",
    "service_objects",
    "interfaces_zones",
    "static_routes",
    "access_policies",
    "nat",
    "identity",
    "inspection",
];
fn features(value: Option<&Value>) -> Result<Value, &'static str> {
    let Some(value) = value else {
        return Ok(json!(FEATURES));
    };
    let a = value.as_array().ok_or(INVALID)?;
    if a.len() > 8
        || a.iter()
            .any(|v| v.as_str().is_none_or(|s| !FEATURES.contains(&s)))
    {
        return Err(INVALID);
    }
    let selected: Vec<&str> = FEATURES
        .iter()
        .copied()
        .filter(|f| a.iter().any(|v| v == f))
        .collect();
    if selected.len() != a.len() {
        return Err(INVALID);
    }
    Ok(json!(selected))
}
fn context(value: &Value) -> Result<Value, &'static str> {
    let o = value.as_object().ok_or(INVALID)?;
    match value["kind"].as_str() {
        Some("global")
            if o.len() == 1 || (o.len() == 2 && value.get("vdom") == Some(&Value::Null)) =>
        {
            Ok(json!({"kind":"global","vdom":null}))
        }
        Some("vdom") if o.len() == 2 => {
            let v = value["vdom"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 1024)
                .ok_or(INVALID)?;
            Ok(json!({"kind":"vdom","vdom":v}))
        }
        _ => Err(INVALID),
    }
}
fn runtime_error(e: runtime::Error) -> &'static str {
    match e {
        runtime::Error::Busy => BUSY,
        runtime::Error::Stale | runtime::Error::Missing | runtime::Error::NotOwned => STALE,
        runtime::Error::Unsupported => UNSUPPORTED,
        _ => UNAVAILABLE,
    }
}
fn id_field<'a>(v: &'a Value, k: &str) -> Result<&'a str, &'static str> {
    let s = v[k].as_str().ok_or(INVALID)?;
    if s.is_empty()
        || s.len() > 128
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(INVALID);
    }
    Ok(s)
}
fn valid_source_rows(view: &Value, binding: &Value, request: &Value) -> bool {
    let Some(root) = view.as_object() else {
        return false;
    };
    if root.len() != 8
        || view["binding"] != *binding
        || view["category"] != request["category"]
        || view["offset"] != request["offset"]
        || view["limit"] != request["limit"]
    {
        return false;
    }
    let (keys, kinds): (&[&str], &[&str]) = match request["category"].as_str() {
        Some("policies") => (
            &[
                "policyId",
                "name",
                "enabled",
                "action",
                "from",
                "to",
                "source",
                "destination",
                "service",
                "schedule",
                "identity",
                "inspection",
                "logging",
            ],
            &["ipv4-policy", "ipv6-policy", "uninterpreted"],
        ),
        Some("nat") => (
            &[
                "name",
                "enabled",
                "mode",
                "from",
                "to",
                "originalSource",
                "originalDestination",
                "originalService",
                "translatedSource",
                "translatedDestination",
                "translatedService",
            ],
            &["policy-snat", "central-snat", "vip", "uninterpreted"],
        ),
        Some("objects") => (
            &["name", "value", "members"],
            &[
                "address",
                "address-group",
                "ipv6-address",
                "ipv6-address-group",
                "service",
                "service-group",
                "uninterpreted",
            ],
        ),
        Some("interfaces") => (
            &["name", "address", "vdom", "members"],
            &["interface", "zone", "uninterpreted"],
        ),
        Some("routes") => (
            &[
                "destination",
                "gateway",
                "interface",
                "distance",
                "priority",
                "vrf",
            ],
            &["static-route", "static6-route", "uninterpreted"],
        ),
        _ => return false,
    };
    let (Some(total), Some(matched), Some(rows), Some(scope)) = (
        view["total"].as_u64(),
        view["matched"].as_u64(),
        view["rows"].as_array(),
        view["scope"].as_str(),
    ) else {
        return false;
    };
    if matched > total
        || rows.len() > request["limit"].as_u64().unwrap_or(0) as usize
        || !matches!(scope, "selected" | "not_selected")
        || scope == "not_selected" && (total != 0 || matched != 0 || !rows.is_empty())
        || rows.len() as u64 > matched.saturating_sub(request["offset"].as_u64().unwrap_or(0))
    {
        return false;
    }
    rows.iter().all(|row| {
        let (Some(r), Some(cells), Some(limited), Some(kind), Some(id)) = (
            row.as_object(),
            row["cells"].as_object(),
            row["limitedFields"].as_array(),
            row["type"].as_str(),
            row["id"].as_str(),
        ) else {
            return false;
        };
        r.len() == 5
            && kinds.contains(&kind)
            && id.len() == 66
            && id.starts_with("r_")
            && valid_digest(&json!(&id[2..]))
            && row["order"].as_u64().is_some_and(|v| v > 0)
            && cells.len() == keys.len()
            && keys.iter().all(|key| {
                cells
                    .get(*key)
                    .and_then(Value::as_str)
                    .is_some_and(|value| value.chars().count() <= 512)
            })
            && limited.len() <= keys.len()
            && limited.iter().enumerate().all(|(i, key)| {
                key.as_str()
                    .is_some_and(|value| keys.contains(&value) && !limited[..i].contains(key))
            })
    })
}
fn valid_digest(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}
fn identity(v: &Value) -> Result<JobIdentity, &'static str> {
    let o = v.as_object().ok_or(INVALID)?;
    if o.len() != 4 {
        return Err(INVALID);
    }
    let number = |k: &str| {
        v[k].as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0 && *n <= i32::MAX as u32)
            .ok_or(INVALID)
    };
    Ok(JobIdentity {
        project_id: id_field(v, "projectId")?.into(),
        job_id: id_field(v, "jobId")?.into(),
        attempt: number("attempt")?,
        generation: number("generation")?,
    })
}
fn identity_json(id: &JobIdentity) -> Value {
    json!({"projectId":id.project_id,"jobId":id.job_id,"attempt":id.attempt,"generation":id.generation})
}
fn private_root(root: &Path) -> Result<(), &'static str> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        match std::fs::DirBuilder::new().mode(0o700).create(root) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err(UNAVAILABLE),
        }
        let m = std::fs::symlink_metadata(root).map_err(|_| UNAVAILABLE)?;
        // SAFETY: geteuid has no arguments or memory preconditions.
        if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o7777 != 0o700 {
            return Err(UNAVAILABLE);
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = root;
        Err(UNSUPPORTED)
    }
}

pub const COMMAND: &str = "firewall_migration_call";
pub const INVALID: &str = "FW_MIGRATION_INVALID_REQUEST";
pub const DENIED: &str = "FW_MIGRATION_CALLER_DENIED";
pub const UNAVAILABLE: &str = "FW_MIGRATION_UNAVAILABLE";
const OPERATIONS: &[&str] = &[
    "capabilities",
    "vaults",
    "create_vault",
    "unlock",
    "choose_import",
    "list_projects",
    "start",
    "status",
    "cancel",
    "review",
    "source_rows",
    "recommend_issues",
    "source_excerpt",
    "reassess",
];

/// Owns admitted bounded fields; SDK-preparsed JSON admission is not a pre-parser memory guarantee.
pub struct Admitted {
    operation: String,
    request_id: String,
    payload: Value,
    key: ResponseKey,
    binding: ResponseBinding,
}
impl Admitted {
    pub fn operation(&self) -> &str {
        &self.operation
    }
    pub fn payload(&self) -> &Value {
        &self.payload
    }
    pub fn finish(self, result: Result<Value, &'static str>) -> Result<SealedReply, &'static str> {
        let inner = match result {
            Ok(data) => {
                json!({"version":1,"operation":self.operation,"requestId":self.request_id,"ok":true,"data":data})
            }
            Err(code) => {
                json!({"version":1,"operation":self.operation,"requestId":self.request_id,"ok":false,"error":{"code":code}})
            }
        };
        let mut bytes = CappedBytes {
            bytes: Zeroizing::new(Vec::new()),
            cap: 4 * 1024 * 1024,
        };
        if serde_json::to_writer(&mut bytes, &inner).is_err() {
            bytes.bytes.clear();
            let error = json!({"version":1,"operation":self.operation,"requestId":self.request_id,"ok":false,"error":{"code":"FW_MIGRATION_PREVIEW_UNAVAILABLE"}});
            serde_json::to_writer(&mut bytes, &error).map_err(|_| UNAVAILABLE)?;
        }
        response::seal_reply(self.key, self.binding, &bytes.bytes).map_err(|_| UNAVAILABLE)
    }
}
pub fn admit(
    policy: &CallerPolicy,
    label: &str,
    origin: Option<&str>,
    body: &Value,
) -> Result<Admitted, &'static str> {
    policy.check(COMMAND, label, origin).map_err(|_| DENIED)?;
    admission_budget(body)?;
    let object = body.as_object().ok_or(INVALID)?;
    if object.len() != 5 || object.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(INVALID);
    }
    let operation = object
        .get("operation")
        .and_then(Value::as_str)
        .ok_or(INVALID)?;
    if !OPERATIONS.contains(&operation) {
        return Err(INVALID);
    }
    let payload = object.get("payload").ok_or(INVALID)?;
    validate_payload(operation, payload)?;
    let request_id = object
        .get("requestId")
        .and_then(Value::as_str)
        .ok_or(INVALID)?;
    let key_bytes = object
        .get("replyKey")
        .and_then(Value::as_array)
        .ok_or(INVALID)?;
    if key_bytes.len() != 32 {
        return Err(INVALID);
    }
    let mut key = Zeroizing::new([0u8; 32]);
    for (out, n) in key.iter_mut().zip(key_bytes) {
        *out = n
            .as_u64()
            .and_then(|v| u8::try_from(v).ok())
            .ok_or(INVALID)?;
    }
    let key = ResponseKey::parse(key.as_ref()).map_err(|_| INVALID)?;
    let binding = ResponseBinding::new(operation, request_id).map_err(|_| INVALID)?;
    Ok(Admitted {
        operation: operation.into(),
        request_id: request_id.into(),
        payload: if matches!(operation, "create_vault" | "unlock") {
            Value::Null
        } else {
            payload.clone()
        },
        key,
        binding,
    })
}
struct CappedBytes {
    bytes: Zeroizing<Vec<u8>>,
    cap: usize,
}
impl std::io::Write for CappedBytes {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.cap.saturating_sub(self.bytes.len()) {
            return Err(std::io::Error::from(std::io::ErrorKind::FileTooLarge));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn admission_budget(value: &Value) -> Result<(), &'static str> {
    fn visit(
        value: &Value,
        depth: usize,
        nodes: &mut usize,
        bytes: &mut usize,
    ) -> Result<(), &'static str> {
        *nodes += 1;
        if depth > 32 || *nodes > 32768 {
            return Err(INVALID);
        }
        *bytes = bytes.saturating_add(match value {
            Value::String(s) => s.len() + 2,
            Value::Number(_) => 24,
            _ => 4,
        });
        if *bytes > 1024 * 1024 {
            return Err(INVALID);
        }
        match value {
            Value::Array(a) => {
                for v in a {
                    visit(v, depth + 1, nodes, bytes)?;
                }
            }
            Value::Object(o) => {
                for (k, v) in o {
                    *bytes = bytes.saturating_add(k.len() + 3);
                    visit(v, depth + 1, nodes, bytes)?;
                }
            }
            _ => (),
        }
        Ok(())
    }
    visit(value, 0, &mut 0, &mut 0)?;
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            if b.len() > (1024usize * 1024).saturating_sub(self.0) {
                return Err(std::io::Error::from(std::io::ErrorKind::FileTooLarge));
            }
            self.0 += b.len();
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    serde_json::to_writer(&mut Count(0), value).map_err(|_| INVALID)
}
fn validate_payload(operation: &str, payload: &Value) -> Result<(), &'static str> {
    let p = payload.as_object().ok_or(INVALID)?;
    let (required, optional): (&[&str], &[&str]) = match operation {
        "capabilities" | "vaults" | "list_projects" => (&[], &[]),
        "create_vault" | "unlock" => (&["name", "passphrase"], &[]),
        "choose_import" => (&["envelopeId"], &[]),
        "start" => (
            &["projectId", "snapshotId", "kind"],
            &["context", "bindUnwrapped", "selected"],
        ),
        "status" | "cancel" | "review" => (&["identity"], &[]),
        "source_rows" => (
            &[
                "identity", "binding", "category", "offset", "limit", "query",
            ],
            &[],
        ),
        "recommend_issues" => (&["identity", "binding", "findingKey"], &[]),
        "source_excerpt" => (
            &[
                "identity",
                "binding",
                "findingKey",
                "exampleIndex",
                "offsetLine",
            ],
            &[],
        ),
        "reassess" => (
            &["identity", "baselineBinding"],
            &["selected", "answerProposals"],
        ),
        _ => return Err(INVALID),
    };
    if required.iter().any(|k| !p.contains_key(*k))
        || p.keys()
            .any(|k| !required.contains(&k.as_str()) && !optional.contains(&k.as_str()))
    {
        return Err(INVALID);
    }
    // Borrowed validation only: no payload/string clone or native operation before this completes.
    match operation {
        "choose_import" => {
            let s = payload["envelopeId"].as_str().ok_or(INVALID)?;
            if s.is_empty() || s.len() > 128 || s.contains(['/', '\\']) {
                return Err(INVALID);
            }
        }
        "start" => {
            id_field(payload, "projectId")?;
            id_field(payload, "snapshotId")?;
            if !matches!(payload["kind"].as_str(), Some("discover" | "analyze")) {
                return Err(INVALID);
            }
            if let Some(ctx) = p.get("context") {
                check_context(ctx)?;
            }
            if let Some(bind) = p.get("bindUnwrapped") {
                bind.as_bool().ok_or(INVALID)?;
            }
            if let Some(selected) = p.get("selected") {
                check_features(selected)?;
            }
        }
        "status" | "cancel" | "review" | "reassess" | "source_rows" | "recommend_issues"
        | "source_excerpt" => {
            let i = &payload["identity"];
            let o = i.as_object().ok_or(INVALID)?;
            if o.len() != 4 {
                return Err(INVALID);
            }
            id_field(i, "projectId")?;
            id_field(i, "jobId")?;
            for key in ["attempt", "generation"] {
                if i[key]
                    .as_u64()
                    .is_none_or(|n| n == 0 || n > i32::MAX as u64)
                {
                    return Err(INVALID);
                }
            }
            if operation == "recommend_issues"
                && (!valid_binding(&payload["binding"])
                    || payload["findingKey"].as_str().is_none_or(|s| {
                        s.is_empty()
                            || s.len() > 128
                            || !s.bytes().all(|b| {
                                b.is_ascii_lowercase()
                                    || b.is_ascii_digit()
                                    || b == b'_'
                                    || b == b':'
                            })
                    }))
            {
                return Err(INVALID);
            }
            if operation == "source_excerpt"
                && (!valid_binding(&payload["binding"])
                    || payload["findingKey"].as_str().is_none_or(|s| {
                        s.is_empty()
                            || s.len() > 128
                            || !s.bytes().all(|b| {
                                b.is_ascii_lowercase()
                                    || b.is_ascii_digit()
                                    || b == b'_'
                                    || b == b':'
                            })
                    })
                    || payload["exampleIndex"].as_u64().is_none_or(|n| n > 2)
                    || payload["offsetLine"]
                        .as_u64()
                        .is_none_or(|n| n > 16 * 1024 * 1024))
            {
                return Err(INVALID);
            }
            if operation == "source_rows" {
                let b = &payload["binding"];
                if !b.is_null() {
                    let o = b.as_object().ok_or(INVALID)?;
                    if o.len() != 3
                        || ["sourceSha256", "contextKey", "assessmentDigest"]
                            .iter()
                            .any(|key| !valid_digest(&b[key]))
                    {
                        return Err(INVALID);
                    }
                }
                if !matches!(
                    payload["category"].as_str(),
                    Some("policies" | "nat" | "objects" | "interfaces" | "routes")
                ) || payload["offset"].as_u64().is_none_or(|n| n > 1_000_000)
                    || payload["limit"]
                        .as_u64()
                        .is_none_or(|n| !(1..=25).contains(&n))
                    || payload["query"]
                        .as_str()
                        .is_none_or(|s| s.chars().count() > 160)
                {
                    return Err(INVALID);
                }
            }
            if operation == "reassess" {
                let b = payload["baselineBinding"].as_object().ok_or(INVALID)?;
                if b.len() != 3 {
                    return Err(INVALID);
                }
                for key in ["sourceSha256", "contextKey", "assessmentDigest"] {
                    if b.get(key).and_then(Value::as_str).is_none_or(|s| {
                        s.len() != 64
                            || !s
                                .bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    }) {
                        return Err(INVALID);
                    }
                }
                if let Some(selected) = p.get("selected") {
                    check_features(selected)?;
                }
                if let Some(rows) = p.get("answerProposals") {
                    if rows.as_array().is_none_or(|r| r.len() > 4096) {
                        return Err(INVALID);
                    }
                }
            }
        }
        _ => (),
    }
    Ok(())
}
fn check_features(value: &Value) -> Result<(), &'static str> {
    let rows = value.as_array().ok_or(INVALID)?;
    if rows.len() > 8 {
        return Err(INVALID);
    }
    for (i, row) in rows.iter().enumerate() {
        let s = row.as_str().ok_or(INVALID)?;
        if !FEATURES.contains(&s) || rows[..i].contains(row) {
            return Err(INVALID);
        }
    }
    Ok(())
}
fn check_context(value: &Value) -> Result<(), &'static str> {
    let o = value.as_object().ok_or(INVALID)?;
    match value["kind"].as_str() {
        Some("global")
            if o.len() == 1 || (o.len() == 2 && value.get("vdom") == Some(&Value::Null)) =>
        {
            Ok(())
        }
        Some("vdom")
            if o.len() == 2
                && value["vdom"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.len() <= 1024) =>
        {
            Ok(())
        }
        _ => Err(INVALID),
    }
}
