//! Bounded native source-only composition. No runtime mount or execution authority.
use crate::firewall_migration::{
    analysis_body::{self, AssessmentBinding, SourceBinding},
    analysis_protocol::{ArtifactRef, Hello, Identity, OutputFormat, OutputSlot, Purpose},
    bootstrap::{
        self, Attempt, CleanupObservation, Diagnostic, DiagnosticCode as D,
        DiagnosticStage as Stage, Kind, OutputClaim, State,
    },
    controller::{self, Controller, Timeouts},
    files,
    service::{self, Publication, Service},
    store::{ArtifactMetadata, Owner, Store},
};
use crate::vault::VaultLock;
use parking_lot::Mutex;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::{
    fmt,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    Metadata,
    Binding,
    Body,
    Cancelled,
    Locked,
    Publication,
    Interrupted,
    Worker,
    Unsupported,
}
impl Code {
    fn name(self) -> &'static str {
        match self {
            Self::Metadata => "FW_FLOW_METADATA",
            Self::Binding => "FW_FLOW_BINDING",
            Self::Body => "FW_FLOW_BODY",
            Self::Cancelled => "FW_FLOW_CANCELLED",
            Self::Locked => "FW_FLOW_LOCKED",
            Self::Publication => "FW_FLOW_PUBLICATION",
            Self::Interrupted => "FW_FLOW_INTERRUPTED",
            Self::Worker => "FW_FLOW_WORKER",
            Self::Unsupported => "FW_FLOW_UNSUPPORTED",
        }
    }
    fn state(self) -> State {
        match self {
            Self::Cancelled => State::Cancelled,
            Self::Metadata
            | Self::Locked
            | Self::Publication
            | Self::Interrupted
            | Self::Unsupported => State::Interrupted,
            Self::Binding | Self::Body | Self::Worker => State::Failed,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopOutcome {
    NotStarted,
    Recorded,
    NotRecorded,
}
/// Source-free owned failure. NotRecorded means stop CAS/storage failed, NOT that it is safe to retry.
pub struct Error {
    pub code: Code,
    #[allow(
        dead_code,
        reason = "Retained stop outcome for explicit failure inspection"
    )]
    pub stop: StopOutcome,
    /// Last locally owned CAS value (or the exact stopped value), never a fetched newer retry.
    #[allow(
        dead_code,
        reason = "Retained locally owned CAS evidence for explicit failure inspection"
    )]
    pub attempt: Option<Box<Attempt>>,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code.name())
    }
}
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for Error {}
/// Read-only source result; neither this value nor any cleanup signal grants target authority.
pub struct SourceResult {
    #[allow(
        dead_code,
        reason = "Retained source attempt for explicit caller inspection"
    )]
    pub attempt: Attempt,
    #[allow(
        dead_code,
        reason = "Retained source artifact for explicit caller inspection"
    )]
    pub artifact: ArtifactRef,
    #[allow(
        dead_code,
        reason = "Retained cleanup observation, not approval authority"
    )]
    pub cleanup: CleanupObservation,
}
impl fmt::Debug for SourceResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FW_FLOW_SOURCE_RESULT")
    }
}
/// One-use native bookkeeping, not approval or process authority. Never an IPC input.
/// Dropping this ticket leaves persisted state observational; it does not report cleanup.
pub struct StartedSource {
    attempt: Attempt,
    issuer: Arc<()>,
}
impl StartedSource {
    /// Borrowed native metadata for an embedding's source-free identity DTO.
    pub fn attempt(&self) -> &Attempt {
        &self.attempt
    }
}
pub struct SourceFlow {
    issuer: Arc<()>,
    bootstrap: bootstrap::Store,
    metadata: Store,
    service: Service,
    controller: Controller,
}
fn service_code(error: service::Error) -> Code {
    match error {
        service::Error::Cancelled => Code::Cancelled,
        service::Error::Locked => Code::Locked,
        service::Error::Binding | service::Error::UnsupportedKeyVersion => Code::Binding,
        service::Error::Body => Code::Body,
        service::Error::Blob => Code::Publication,
        service::Error::Missing
        | service::Error::Incomplete
        | service::Error::Metadata
        | service::Error::State => Code::Metadata,
    }
}
fn controller_code(error: controller::Error) -> Code {
    match error {
        controller::Error::Cancelled => Code::Cancelled,
        controller::Error::Unsupported => Code::Unsupported,
        controller::Error::Input | controller::Error::State => Code::Binding,
        controller::Error::Protocol | controller::Error::Exit | controller::Error::Worker(_) => {
            Code::Worker
        }
        controller::Error::Startup
        | controller::Error::Io
        | controller::Error::Timeout
        | controller::Error::Cleanup => Code::Interrupted,
    }
}
struct Failure {
    code: Code,
    diagnostic: Diagnostic,
}
impl Failure {
    fn at(code: Code, stage: Stage) -> Self {
        let diagnostic = match code {
            Code::Metadata => D::Metadata,
            Code::Binding => D::Binding,
            Code::Body => D::BodyValidation,
            Code::Cancelled => D::Cancelled,
            Code::Locked => D::Locked,
            Code::Publication => D::Publication,
            Code::Interrupted => D::Transport,
            Code::Worker => D::Protocol,
            Code::Unsupported => D::Unsupported,
        };
        Self {
            code,
            diagnostic: Diagnostic {
                code: diagnostic,
                stage,
            },
        }
    }
    fn controller(error: controller::Error) -> Self {
        use super::analysis_protocol::ErrorCode as W;
        let diagnostic = match error {
            controller::Error::Worker(code) => match code {
                W::InvalidProtocol => D::WorkerInvalidProtocol,
                W::SourceHashMismatch => D::WorkerSourceHashMismatch,
                W::InputsHashMismatch => D::WorkerInputsHashMismatch,
                W::InvalidSource => D::WorkerInvalidSource,
                W::InvalidAnalysisInputs => D::WorkerInvalidAnalysisInputs,
                W::AnalysisFailed => D::WorkerAnalysisFailed,
                W::OutputLimit => D::WorkerOutputLimit,
            },
            controller::Error::Input | controller::Error::State => D::Binding,
            controller::Error::Unsupported => D::Unsupported,
            controller::Error::Startup => D::Startup,
            controller::Error::Protocol => D::Protocol,
            controller::Error::Io => D::Transport,
            controller::Error::Timeout => D::Timeout,
            controller::Error::Cancelled => D::Cancelled,
            controller::Error::Exit => D::Exit,
            controller::Error::Cleanup => D::Cleanup,
        };
        Self {
            code: controller_code(error),
            diagnostic: Diagnostic {
                code: diagnostic,
                stage: Stage::Worker,
            },
        }
    }
}
fn check_cancel(cancel: &AtomicBool) -> Result<(), Code> {
    if cancel.load(Ordering::Acquire) {
        Err(Code::Cancelled)
    } else {
        Ok(())
    }
}
impl SourceFlow {
    /// All components are trusted native configuration. One connection necessarily backs all repositories.
    /// Caller owns migration/FK discipline, runtime/package attestation and exclusive child reaping.
    pub fn new(
        conn: Arc<Mutex<Connection>>,
        blobs: files::Store,
        vault: Arc<VaultLock>,
        controller: Controller,
    ) -> Result<Self, Error> {
        let failure = || Error {
            code: Code::Metadata,
            stop: StopOutcome::NotStarted,
            attempt: None,
        };
        let bootstrap = bootstrap::Store::new(conn.clone()).map_err(|_| failure())?;
        let metadata = Store::new(conn).map_err(|_| failure())?;
        let service = Service::new(metadata.clone(), blobs, vault);
        Ok(Self {
            issuer: Arc::new(()),
            bootstrap,
            metadata,
            service,
            controller,
        })
    }
    /// Persist one exact attempt using short repository calls only; no source or process I/O.
    pub fn start_owned(&self, start: &bootstrap::Start<'_>) -> Result<StartedSource, Error> {
        let attempt = self.bootstrap.start_bootstrap(start).map_err(|_| Error {
            code: Code::Metadata,
            stop: StopOutcome::NotStarted,
            attempt: None,
        })?;
        Ok(StartedSource {
            attempt,
            issuer: self.issuer.clone(),
        })
    }
    /// One fresh attempt only. Blocking; no automatic resume/replay, target work or plaintext paths.
    #[allow(
        dead_code,
        reason = "Retained explicit source-flow entry point; no automatic launch"
    )]
    pub fn run(
        &self,
        start: &bootstrap::Start<'_>,
        timeouts: Timeouts,
        cancel: Arc<AtomicBool>,
    ) -> Result<SourceResult, Error> {
        check_cancel(&cancel).map_err(|code| Error {
            code,
            stop: StopOutcome::NotStarted,
            attempt: None,
        })?;
        let started = self.start_owned(start)?;
        self.run_started(started, timeouts, cancel)
    }
    /// Consume a ticket on the blocking worker. The creating flow must be retained by native code.
    pub fn run_started(
        &self,
        started: StartedSource,
        timeouts: Timeouts,
        cancel: Arc<AtomicBool>,
    ) -> Result<SourceResult, Error> {
        if !Arc::ptr_eq(&self.issuer, &started.issuer) {
            return Err(Error {
                code: Code::Binding,
                stop: StopOutcome::NotStarted,
                attempt: None,
            });
        }
        let mut owned = started.attempt;
        // Compare the complete actual row before any source/key/process I/O. Never adopt latest.
        let valid = self
            .bootstrap
            .get(&owned.project_id, &owned.job_id)
            .map(|actual| actual == owned && actual.state == State::Running)
            .unwrap_or(false);
        let execution = if valid {
            check_cancel(&cancel)
                .map_err(|c| Failure::at(c, Stage::Runtime))
                .and_then(|()| self.execute(&mut owned, timeouts, cancel))
        } else {
            Err(Failure::at(Code::Metadata, Stage::Metadata))
        };
        match execution {
            Ok(result) => Ok(result),
            Err(Failure { code, diagnostic }) => {
                // Never reload latest and stop it: cancel/retry may have won during I/O.
                let (attempt, stop) = match self.bootstrap.stop_with_diagnostic(
                    &owned,
                    code.state(),
                    Some(diagnostic),
                ) {
                    Ok(stopped) => (stopped, StopOutcome::Recorded),
                    Err(_) => (owned, StopOutcome::NotRecorded),
                };
                Err(Error {
                    code,
                    stop,
                    attempt: Some(Box::new(attempt)),
                })
            }
        }
    }
    fn protected(
        &self,
        a: &Attempt,
        id: &str,
        role: &str,
        cancel: &AtomicBool,
    ) -> Result<(ArtifactRef, Zeroizing<Vec<u8>>), Code> {
        let m = self
            .metadata
            .artifact(&a.project_id, id)
            .map_err(|_| Code::Metadata)?;
        let p = self
            .metadata
            .project(&a.project_id)
            .map_err(|_| Code::Metadata)?;
        if m.id != id
            || m.project_id != a.project_id
            || m.owner_kind != "snapshot"
            || m.owner_id != a.snapshot_id
            || m.format != role
            || m.format_version != 1
            || m.state != "finished"
            || m.envelope_id != p.envelope_id
            || m.key_version != p.key_version
            || m.job_attempt.is_some()
            || m.job_generation.is_some()
        {
            return Err(Code::Binding);
        }
        if role == "source_text"
            && (id != a.source_artifact_id
                || m.plaintext_sha256 != a.source_sha256
                || m.plaintext_bytes != a.source_bytes)
        {
            return Err(Code::Binding);
        }
        let bytes = self
            .service
            .read(&a.project_id, id, cancel)
            .map_err(service_code)?;
        if bytes.len() as u64 != m.plaintext_bytes
            || hex::encode(Sha256::digest(&bytes)) != m.plaintext_sha256
        {
            return Err(Code::Binding);
        }
        Ok((reference(&m), bytes))
    }
    fn execute(
        &self,
        owned: &mut Attempt,
        timeouts: Timeouts,
        cancel: Arc<AtomicBool>,
    ) -> Result<SourceResult, Failure> {
        let (source_ref, source) = self
            .protected(owned, &owned.source_artifact_id, "source_text", &cancel)
            .map_err(|c| Failure::at(c, Stage::Source))?;
        let source_binding = SourceBinding::from_source(&source)
            .map_err(|_| Failure::at(Code::Body, Stage::Source))?;
        let inputs = owned
            .analysis_inputs_artifact_id
            .as_deref()
            .map(|id| {
                self.protected(owned, id, "analysis_inputs", &cancel)
                    .map_err(|c| Failure::at(c, Stage::Inputs))
            })
            .transpose()?;
        let assessment = inputs
            .as_ref()
            .map(|(r, bytes)| AssessmentBinding::from_inputs(bytes, r, &source_binding))
            .transpose()
            .map_err(|_| Failure::at(Code::Body, Stage::Inputs))?;
        let (purpose, format) = match owned.kind {
            Kind::Discover => (Purpose::Discover, OutputFormat::SourceInventory),
            Kind::Analyze => (Purpose::Analyze, OutputFormat::SourceAssessment),
        };
        let identity = Identity {
            project_id: owned.project_id.clone(),
            snapshot_id: owned.snapshot_id.clone(),
            job_id: owned.job_id.clone(),
            process_token: owned.process_token.clone(),
            attempt: owned.attempt,
            generation: owned.generation,
        };
        let hello = Hello {
            purpose,
            source: source_ref,
            analysis_inputs: inputs.as_ref().map(|(r, _)| r.clone()),
            output_slot: OutputSlot {
                artifact_id: owned.output_artifact_id.clone(),
                format,
            },
        };
        let mut session = self
            .controller
            .begin(
                &identity,
                hello,
                &source,
                inputs.as_ref().map(|(_, bytes)| bytes.as_slice()),
                timeouts,
                cancel.clone(),
            )
            .map_err(Failure::controller)?;
        // begin has transmitted both bodies and closed stdin; only necessary native bindings survive.
        drop(source);
        drop(inputs);
        let header = session.receive_header().map_err(Failure::controller)?;
        if header.artifact_id != owned.output_artifact_id || header.format != format {
            return Err(Failure::at(Code::Binding, Stage::OutputValidation));
        }
        *owned = self
            .bootstrap
            .admit_output(
                owned,
                &OutputClaim {
                    project_id: &owned.project_id,
                    snapshot_id: &owned.snapshot_id,
                    job_id: &owned.job_id,
                    attempt: owned.attempt,
                    generation: owned.generation,
                    process_token: &owned.process_token,
                    sequence: 1,
                    slot_id: &owned.output_slot_id,
                    format: &owned.output_format,
                    plaintext_bytes: header.byte_length,
                    plaintext_sha256: &header.sha256,
                },
            )
            .map_err(|_| Failure::at(Code::Metadata, Stage::Metadata))?;
        let received = session.read_output().map_err(Failure::controller)?;
        if received.identity != identity || received.output != header {
            return Err(Failure::at(Code::Binding, Stage::OutputValidation));
        }
        // Fixed trusted Python TCB owns FULL nested schema/canonical/original reprojection.
        // This native gate checks only strict roots, actual bindings, semantic version and read-only flags.
        let bytes = analysis_body::gate_output(
            &received.bytes,
            format,
            &source_binding,
            assessment.as_ref(),
        )
        .map_err(|_| Failure::at(Code::Body, Stage::OutputValidation))?;
        check_cancel(&cancel).map_err(|c| Failure::at(c, Stage::OutputValidation))?;
        // Already reserved by atomic admission; never generate/recover/replay a known blob here.
        let reserved = self
            .metadata
            .artifact(&owned.project_id, &owned.output_artifact_id)
            .map_err(|_| Failure::at(Code::Metadata, Stage::Publication))?;
        if reserved.state != "reserved"
            || reserved.plaintext_sha256 != header.sha256
            || reserved.plaintext_bytes != header.byte_length
        {
            return Err(Failure::at(Code::Binding, Stage::Publication));
        }
        let published = self
            .service
            .publish(
                &Publication {
                    project_id: &owned.project_id,
                    artifact_id: &owned.output_artifact_id,
                    owner_kind: Owner::Snapshot,
                    owner_id: &owned.snapshot_id,
                    format: &owned.output_format,
                    format_version: 1,
                },
                bytes,
                None,
                &cancel,
            )
            .map_err(|e| Failure::at(service_code(e), Stage::Publication))?;
        let readback = self
            .service
            .read(&owned.project_id, &owned.output_artifact_id, &cancel)
            .map_err(|e| Failure::at(service_code(e), Stage::Publication))?;
        if readback.as_slice() != bytes
            || hex::encode(Sha256::digest(&readback)) != header.sha256
            || readback.len() as u64 != header.byte_length
        {
            return Err(Failure::at(Code::Binding, Stage::Publication));
        }
        drop(readback);
        check_cancel(&cancel).map_err(|c| Failure::at(c, Stage::Publication))?;
        let group_signal = match received.group_signal {
            controller::GroupSignal::Delivered => bootstrap::GroupSignal::Delivered,
            controller::GroupSignal::Absent => bootstrap::GroupSignal::Absent,
            controller::GroupSignal::PermissionUnconfirmed => {
                bootstrap::GroupSignal::PermissionUnconfirmed
            }
        };
        // Successful actual Controller::read_output is the leader-reaped invariant; no other path finishes.
        let cleanup = CleanupObservation {
            leader_reaped: true,
            group_signal,
        };
        let finished = self
            .bootstrap
            .finish_output_observed(owned, &owned.output_artifact_id, &header.sha256, 2, cleanup)
            .map_err(|_| Failure::at(Code::Metadata, Stage::Metadata))?;
        Ok(SourceResult {
            attempt: finished,
            artifact: reference(&published),
            cleanup,
        })
    }
}
fn reference(m: &ArtifactMetadata) -> ArtifactRef {
    ArtifactRef {
        artifact_id: m.id.clone(),
        sha256: m.plaintext_sha256.clone(),
        byte_length: m.plaintext_bytes,
    }
}
