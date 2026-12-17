//! Native source-job ownership only. No IPC, recovery, approval or protected read API.
use crate::firewall_migration::{
    bootstrap::{
        self, Attempt, CleanupObservation, Diagnostic, DiagnosticCode, DiagnosticStage, State,
    },
    bootstrap_flow::SourceFlow,
    controller::{Controller, Timeouts},
    files,
    runtime_lease::Lease,
};
use crate::vault::VaultLock;
use parking_lot::Mutex;
use rusqlite::Connection;
use std::{
    fmt,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::JoinHandle,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Busy,
    Closing,
    Stale,
    NotOwned,
    Missing,
    Metadata,
    Spawn,
    StopUnrecorded,
    Unsupported,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Busy => "FW_RUNTIME_BUSY",
            Self::Closing => "FW_RUNTIME_CLOSING",
            Self::Stale => "FW_RUNTIME_STALE",
            Self::NotOwned => "FW_RUNTIME_NOT_OWNED",
            Self::Missing => "FW_RUNTIME_MISSING",
            Self::Metadata => "FW_RUNTIME_METADATA",
            Self::Spawn => "FW_RUNTIME_SPAWN",
            Self::StopUnrecorded => "FW_RUNTIME_STOP_UNRECORDED",
            Self::Unsupported => "FW_RUNTIME_UNSUPPORTED",
        })
    }
}
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for Error {}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobIdentity {
    pub project_id: String,
    pub job_id: String,
    pub attempt: u32,
    pub generation: u32,
}
impl JobIdentity {
    fn from_attempt(a: &Attempt) -> Self {
        Self {
            project_id: a.project_id.clone(),
            job_id: a.job_id.clone(),
            attempt: a.attempt,
            generation: a.generation,
        }
    }
    fn matches(&self, a: &Attempt) -> bool {
        *self == Self::from_attempt(a)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cleanup {
    MissingUnknown,
    Observed(CleanupObservation),
}
#[derive(Debug)]
pub struct Status {
    pub state: State,
    pub owned: bool,
    pub cancellation_requested: bool,
    pub result_artifact_id: Option<String>,
    #[allow(
        dead_code,
        reason = "Retained cleanup observation for explicit status inspection"
    )]
    pub cleanup: Cleanup,
    pub diagnostic: Option<Diagnostic>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cancellation {
    Requested,
}
struct Live {
    owned: Attempt,
    cancel: Arc<AtomicBool>,
    task: JoinHandle<()>,
}
#[derive(Default)]
struct Inner {
    closing: bool,
    live: Option<Live>,
}
/// Caller attests the lease/DB/profile association, trusted roots and installed worker TCB.
/// The constructor does not prove those associations or run startup recovery.
pub struct Runtime {
    flow: SourceFlow,
    bootstrap: bootstrap::Store,
    lease: Arc<Lease>,
    inner: Mutex<Inner>,
    #[cfg(test)]
    pub(crate) hooks: Hooks,
}
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Hooks {
    pub gate: Mutex<Option<(Arc<std::sync::Barrier>, Arc<std::sync::Barrier>)>>,
    pub fail_spawn: AtomicBool,
    pub panic: AtomicBool,
}
fn metadata(e: bootstrap::Error) -> Error {
    match e {
        bootstrap::Error::Missing => Error::Missing,
        _ => Error::Metadata,
    }
}
impl Runtime {
    pub fn new(
        db: Arc<Mutex<Connection>>,
        files: files::Store,
        vault: Arc<VaultLock>,
        controller: Controller,
        lease: Arc<Lease>,
    ) -> Result<Self, Error> {
        if !cfg!(unix) {
            return Err(Error::Unsupported);
        }
        let bootstrap = bootstrap::Store::new(db.clone()).map_err(metadata)?;
        let flow = SourceFlow::new(db, files, vault, controller).map_err(|_| Error::Metadata)?;
        Ok(Self {
            flow,
            bootstrap,
            lease,
            inner: Mutex::new(Inner::default()),
            #[cfg(test)]
            hooks: Hooks::default(),
        })
    }
    fn current(&self, id: &JobIdentity) -> Result<Attempt, Error> {
        let a = self
            .bootstrap
            .get(&id.project_id, &id.job_id)
            .map_err(metadata)?;
        if !id.matches(&a) {
            return Err(Error::Stale);
        }
        Ok(a)
    }
    // Join only a proven finished thread, never while holding a database guard.
    fn reap(&self, inner: &mut Inner) -> Result<(), Error> {
        if !inner
            .live
            .as_ref()
            .is_some_and(|live| live.task.is_finished())
        {
            return Ok(());
        }
        // Keep ownership and capacity until metadata proves repair is complete or unnecessary.
        let live = inner.live.as_ref().expect("finished live entry");
        let a = self
            .bootstrap
            .get(&live.owned.project_id, &live.owned.job_id)
            .map_err(metadata)?;
        if JobIdentity::from_attempt(&live.owned).matches(&a)
            && a.process_token == live.owned.process_token
            && matches!(a.state, State::Running | State::Publishing)
        {
            self.bootstrap
                .stop_with_diagnostic(
                    &a,
                    State::Interrupted,
                    Some(Diagnostic {
                        code: DiagnosticCode::Repair,
                        stage: DiagnosticStage::Runtime,
                    }),
                )
                .map_err(|_| Error::StopUnrecorded)?;
        }
        let live = inner.live.take().expect("finished live entry");
        // Discard panic payloads; do not log source-bearing arbitrary payloads.
        let _ = live.task.join();
        Ok(())
    }
    pub fn status(&self, id: &JobIdentity) -> Result<Status, Error> {
        let mut inner = self.inner.lock();
        // Validate before any reaping repair: stale callers cannot operate on a retry.
        self.current(id)?;
        self.reap(&mut inner)?;
        let a = self.current(id)?;
        let live = inner.live.as_ref().filter(|live| id.matches(&live.owned));
        let cleanup = self
            .bootstrap
            .cleanup_observation(&id.project_id, &id.job_id, id.attempt)
            .map_err(metadata)?;
        Ok(Status {
            state: a.state,
            diagnostic: a.diagnostic,
            owned: live.is_some(),
            cancellation_requested: live.is_some_and(|live| live.cancel.load(Ordering::Acquire)),
            result_artifact_id: a.result_artifact_id,
            cleanup: cleanup.map_or(Cleanup::MissingUnknown, Cleanup::Observed),
        })
    }
    /// Cooperative request only, never a fabricated persisted Cancelled transition.
    pub fn cancel(&self, id: &JobIdentity) -> Result<Cancellation, Error> {
        let mut inner = self.inner.lock();
        self.current(id)?;
        self.reap(&mut inner)?;
        self.current(id)?;
        let live = inner
            .live
            .as_ref()
            .filter(|live| id.matches(&live.owned))
            .ok_or(Error::NotOwned)?;
        live.cancel.store(true, Ordering::Release);
        Ok(Cancellation::Requested)
    }
    /// App/profile shutdown only. A tab closing must not call this method.
    /// Never waits for active work or promises a hard cleanup deadline.
    pub fn shutdown(&self) -> Result<(), Error> {
        let mut inner = self.inner.lock();
        inner.closing = true;
        if let Some(live) = &inner.live {
            live.cancel.store(true, Ordering::Release);
        }
        self.reap(&mut inner)
    }
    /// Short metadata work only; the consumed ticket runs on an owned std thread.
    pub fn start(
        self: &Arc<Self>,
        start: &bootstrap::Start<'_>,
        timeouts: Timeouts,
    ) -> Result<JobIdentity, Error> {
        if !cfg!(unix) {
            return Err(Error::Unsupported);
        }
        let mut inner = self.inner.lock();
        if inner.closing {
            return Err(Error::Closing);
        }
        self.reap(&mut inner)?;
        // ponytail: one slot, not a queue; add concurrency only with a reviewed capacity policy.
        if inner.live.is_some() {
            return Err(Error::Busy);
        }
        let ticket = self.flow.start_owned(start).map_err(|_| Error::Metadata)?;
        let owned = ticket.attempt().clone();
        let id = JobIdentity::from_attempt(&owned);
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let runtime = self.clone();
        let lease = self.lease.clone();
        #[cfg(test)]
        let fail_spawn = self.hooks.fail_spawn.swap(false, Ordering::AcqRel);
        #[cfg(not(test))]
        let fail_spawn = false;
        let work = move || {
            // Both runtime and task retain the lease; a dropped facade cannot release ownership.
            let _lease = lease;
            #[cfg(test)]
            {
                let gate = runtime.hooks.gate.lock().take();
                if let Some((entered, release)) = gate {
                    entered.wait();
                    release.wait();
                }
                assert!(
                    !runtime.hooks.panic.swap(false, Ordering::AcqRel),
                    "FW_RUNTIME_TEST_PANIC"
                );
            }
            // Flow records exact owned terminal state; never return body/error payloads to callers.
            let _ = runtime.flow.run_started(ticket, timeouts, worker_cancel);
        };
        let spawned = if fail_spawn {
            drop(work);
            Err(std::io::Error::other("FW_RUNTIME_TEST_SPAWN"))
        } else {
            std::thread::Builder::new()
                .name("fw-source".into())
                .spawn(work)
        };
        match spawned {
            Ok(task) => {
                // Lock spans start/spawn/insert. No caller can observe an unregistered owned task.
                inner.live = Some(Live {
                    owned,
                    cancel,
                    task,
                });
                Ok(id)
            }
            Err(_) => {
                self.bootstrap
                    .stop_with_diagnostic(
                        &owned,
                        State::Interrupted,
                        Some(Diagnostic {
                            code: DiagnosticCode::Spawn,
                            stage: DiagnosticStage::Runtime,
                        }),
                    )
                    .map_err(|_| Error::StopUnrecorded)?;
                Err(Error::Spawn)
            }
        }
    }
}
