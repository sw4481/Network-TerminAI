//! Native-only protected-artifact composition; not wired to commands or workers.
use crate::courses::artifacts::Artifact;
use crate::firewall_migration::{
    artifact, files,
    store::{self, ArtifactMetadata, ArtifactSpec, Job, JobState, Owner, Project, Store},
};
use crate::vault::VaultLock;
use sha2::{Digest, Sha256};
use std::{
    fmt,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Cancelled,
    Locked,
    UnsupportedKeyVersion,
    Missing,
    Binding,
    Body,
    Incomplete,
    Metadata,
    Blob,
    State,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "FW_SERVICE_CANCELLED",
            Self::Locked => "FW_SERVICE_LOCKED",
            Self::UnsupportedKeyVersion => "FW_SERVICE_KEY_VERSION",
            Self::Missing => "FW_SERVICE_MISSING",
            Self::Binding => "FW_SERVICE_BINDING",
            Self::Body => "FW_SERVICE_BODY",
            Self::Incomplete => "FW_SERVICE_INCOMPLETE",
            Self::Metadata => "FW_SERVICE_METADATA",
            Self::Blob => "FW_SERVICE_BLOB",
            Self::State => "FW_SERVICE_STATE",
        })
    }
}
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for Error {}
type Result<T> = std::result::Result<T, Error>;
fn metadata(error: store::Error) -> Error {
    match error {
        store::Error::Missing => Error::Missing,
        store::Error::State => Error::State,
        _ => Error::Metadata,
    }
}
fn cancelled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}
fn owner(kind: Owner) -> &'static str {
    match kind {
        Owner::Snapshot => "snapshot",
        Owner::Revision => "revision",
        Owner::Run => "run",
    }
}
fn valid_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn context(m: &ArtifactMetadata) -> Result<artifact::Context<'_>> {
    let ctx = artifact::Context::new(
        &m.project_id,
        &m.owner_kind,
        &m.owner_id,
        &m.id,
        &m.format,
        m.format_version,
    )
    .map_err(|_| Error::Binding)?;
    let total = files::checked_envelope_len(&ctx, m.plaintext_bytes).map_err(|_| Error::Binding)?;
    if !valid_hash(&m.plaintext_sha256) {
        return Err(Error::Binding);
    }
    match m.state.as_str() {
        "reserved" if m.cipher_sha256.is_none() && m.cipher_bytes.is_none() => (),
        "published" | "finished"
            if m.cipher_bytes == Some(total as u64)
                && m.cipher_sha256.as_deref().is_some_and(valid_hash) => {}
        _ => return Err(Error::Binding),
    }
    if (m.owner_kind == "run") != (m.job_attempt.is_some() && m.job_generation.is_some())
        || (m.owner_kind != "run" && (m.job_attempt.is_some() || m.job_generation.is_some()))
    {
        return Err(Error::Binding);
    }
    Ok(ctx)
}
fn descriptor(m: &ArtifactMetadata) -> Result<Artifact> {
    Ok(Artifact {
        sha256: m.cipher_sha256.clone().ok_or(Error::Incomplete)?,
        bytes: m.cipher_bytes.ok_or(Error::Incomplete)?,
    })
}
fn verify_plain(m: &ArtifactMetadata, plaintext: &[u8]) -> Result<()> {
    if plaintext.len() as u64 != m.plaintext_bytes
        || hex::encode(Sha256::digest(plaintext)) != m.plaintext_sha256
    {
        Err(Error::Body)
    } else {
        Ok(())
    }
}

/// Native intent only, NOT worker/UI authority. The owner must already exist in
/// this project. Future native callers must bind sessions/expected slots before
/// constructing this value; imported/worker-proposed context is not permission.
pub struct Publication<'a> {
    pub project_id: &'a str,
    pub artifact_id: &'a str,
    pub owner_kind: Owner,
    pub owner_id: &'a str,
    pub format: &'a str,
    pub format_version: u32,
}

pub struct Service {
    repo: Store,
    blobs: files::Store,
    vault: Arc<VaultLock>,
}
impl Service {
    /// Components/root are already validated native configuration, never caller paths/keys.
    pub fn new(repo: Store, blobs: files::Store, vault: Arc<VaultLock>) -> Self {
        Self { repo, blobs, vault }
    }
    fn project(&self, project_id: &str) -> Result<Project> {
        let project = self.repo.project(project_id).map_err(metadata)?;
        // Existing native root-key generation only. No active-vault/version fallback.
        if project.key_version != 1 {
            return Err(Error::UnsupportedKeyVersion);
        }
        Ok(project)
    }
    fn load(&self, project_id: &str, artifact_id: &str) -> Result<(Project, ArtifactMetadata)> {
        let p = self.project(project_id)?;
        let m = self
            .repo
            .artifact(project_id, artifact_id)
            .map_err(metadata)?;
        if m.project_id != p.id || m.envelope_id != p.envelope_id || m.key_version != p.key_version
        {
            return Err(Error::Binding);
        }
        context(&m)?;
        Ok((p, m))
    }
    fn expected_job(
        &self,
        project_id: &str,
        owner_id: &str,
        is_run: bool,
        expected: Option<&Job>,
    ) -> Result<Option<Job>> {
        match (is_run, expected) {
            (false, None) => Ok(None),
            (true, Some(expected)) => {
                let current = self.repo.job(project_id, owner_id).map_err(|e| {
                    if e == store::Error::Missing {
                        Error::Binding
                    } else {
                        metadata(e)
                    }
                })?;
                if current != *expected {
                    return Err(Error::Binding);
                }
                Ok(Some(current))
            }
            _ => Err(Error::Binding),
        }
    }
    fn job_scope(&self, m: &ArtifactMetadata, expected: Option<&Job>) -> Result<Option<Job>> {
        let job = self.expected_job(&m.project_id, &m.owner_id, m.owner_kind == "run", expected)?;
        if let Some(job) = &job {
            if m.job_attempt != Some(job.attempt) || m.job_generation != Some(job.generation) {
                return Err(Error::Binding);
            }
        }
        Ok(job)
    }
    fn verified_bytes(
        &self,
        m: &ArtifactMetadata,
        cancel: &AtomicBool,
    ) -> Result<Zeroizing<Vec<u8>>> {
        let ctx = context(m)?;
        let blob = descriptor(m)?;
        cancelled(cancel)?;
        // No repository/DB mutex work inside with_key. Only existing bounded file/AEAD I/O.
        let plaintext = self
            .vault
            .with_key(&m.envelope_id, |key| self.blobs.open(key, &ctx, &blob))
            .ok_or(Error::Locked)?
            .map_err(|_| Error::Blob)?;
        verify_plain(m, &plaintext)?;
        cancelled(cancel)?;
        Ok(plaintext)
    }
    pub fn publish(
        &self,
        request: &Publication<'_>,
        plaintext: &[u8],
        expected: Option<&Job>,
        cancel: &AtomicBool,
    ) -> Result<ArtifactMetadata> {
        cancelled(cancel)?;
        let p = self.project(request.project_id)?;
        let kind = owner(request.owner_kind);
        let job = self.expected_job(
            request.project_id,
            request.owner_id,
            kind == "run",
            expected,
        )?;
        if p.state != "active"
            && !(p.state == "pending_delete"
                && kind == "run"
                && request.format == "worker_message"
                && job
                    .as_ref()
                    .is_some_and(|j| matches!(j.state, JobState::Running | JobState::Uncertain)))
        {
            return Err(Error::State);
        }
        let ctx = artifact::Context::new(
            request.project_id,
            kind,
            request.owner_id,
            request.artifact_id,
            request.format,
            request.format_version,
        )
        .map_err(|_| Error::Binding)?;
        let length = u64::try_from(plaintext.len()).map_err(|_| Error::Body)?;
        files::checked_envelope_len(&ctx, length).map_err(|_| Error::Body)?;
        let digest = hex::encode(Sha256::digest(plaintext));
        cancelled(cancel)?;
        match self.repo.artifact(request.project_id, request.artifact_id) {
            Ok(_) => (),
            Err(store::Error::Missing) => {
                let spec = ArtifactSpec {
                    project_id: request.project_id,
                    id: request.artifact_id,
                    owner_id: request.owner_id,
                    owner_kind: request.owner_kind,
                    format: request.format,
                    format_version: request.format_version,
                    envelope_id: &p.envelope_id,
                    key_version: p.key_version,
                    plaintext_bytes: length,
                    plaintext_sha256: &digest,
                };
                let result = if let Some(job) = expected {
                    self.repo.reserve_run_artifact(job, &spec)
                } else {
                    self.repo.reserve_artifact(&spec)
                };
                if let Err(error) = result {
                    // A concurrent identical reservation may already exist; reload/compare
                    // native bindings below, never interpret a constraint error as authority.
                    if error != store::Error::Conflict
                        || self
                            .repo
                            .artifact(request.project_id, request.artifact_id)
                            .is_err()
                    {
                        return Err(metadata(error));
                    }
                }
            }
            Err(error) => return Err(metadata(error)),
        }
        // Context, role, owner and key reference used for I/O come ONLY from this reload.
        let (_, m) = self.load(request.project_id, request.artifact_id)?;
        if m.owner_id != request.owner_id
            || m.owner_kind != kind
            || m.format != request.format
            || m.format_version != request.format_version
        {
            return Err(Error::Binding);
        }
        if m.plaintext_bytes != length || m.plaintext_sha256 != digest {
            return Err(Error::Body);
        }
        let job = self.job_scope(&m, expected)?;
        if m.state != "reserved" {
            return self.recover_known(&m.project_id, &m.id, expected, cancel);
        }
        if job
            .as_ref()
            .is_some_and(|j| !matches!(j.state, JobState::Running | JobState::Uncertain))
        {
            return Err(Error::State);
        }
        let ctx = context(&m)?;
        cancelled(cancel)?;
        let blob = self
            .vault
            .with_key(&m.envelope_id, |key| {
                cancelled(cancel)?;
                let blob = self
                    .blobs
                    .publish(key, &ctx, plaintext)
                    .map_err(|_| Error::Blob)?;
                let check = self.blobs.open(key, &ctx, &blob).map_err(|_| Error::Blob)?;
                verify_plain(&m, &check)?;
                Ok(blob)
            })
            .ok_or(Error::Locked)??;
        // Key mutex is released before any metadata work. Record owned evidence even
        // when cancellation raced the I/O; do not delete/roll back the encrypted blob.
        self.job_scope(&m, expected)?;
        self.repo
            .mark_published(&m.project_id, &m.id, &blob.sha256, blob.bytes)
            .map_err(metadata)?;
        cancelled(cancel)?;
        self.repo
            .finish_publication(&m.project_id, &m.id, &blob.sha256)
            .map_err(metadata)?;
        self.repo.artifact(&m.project_id, &m.id).map_err(metadata)
    }
    /// Verified historical bytes, not an approval, job admission or readable export.
    pub fn read(
        &self,
        project_id: &str,
        artifact_id: &str,
        cancel: &AtomicBool,
    ) -> Result<Zeroizing<Vec<u8>>> {
        cancelled(cancel)?;
        let (_, m) = self.load(project_id, artifact_id)?;
        if m.state != "finished" {
            return Err(Error::Incomplete);
        }
        self.verified_bytes(&m, cancel)
    }
    /// Reverify a KNOWN descriptor before finishing metadata. Never scan/adopt unknown files.
    pub fn recover_known(
        &self,
        project_id: &str,
        artifact_id: &str,
        expected: Option<&Job>,
        cancel: &AtomicBool,
    ) -> Result<ArtifactMetadata> {
        cancelled(cancel)?;
        let (_, m) = self.load(project_id, artifact_id)?;
        self.job_scope(&m, expected)?;
        if m.state == "reserved" {
            return Err(Error::Incomplete);
        }
        drop(self.verified_bytes(&m, cancel)?);
        self.job_scope(&m, expected)?;
        cancelled(cancel)?;
        if m.state == "published" {
            self.repo
                .finish_publication(
                    &m.project_id,
                    &m.id,
                    m.cipher_sha256.as_deref().ok_or(Error::Incomplete)?,
                )
                .map_err(metadata)?;
        }
        self.repo.artifact(&m.project_id, &m.id).map_err(metadata)
    }
}
