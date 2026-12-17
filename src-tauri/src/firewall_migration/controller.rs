//! Unwired transport-only supervisor. Native configuration, never IPC/source commands.
use crate::firewall_migration::analysis_protocol::{ErrorCode, Hello, Identity, Output};
use std::{
    fmt,
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};
use zeroize::Zeroizing;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Error {
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only controller input validation")
    )]
    Input,
    #[cfg_attr(
        unix,
        allow(
            dead_code,
            reason = "Non-Unix controller reports unsupported transport"
        )
    )]
    Unsupported,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only controller startup error")
    )]
    Startup,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only controller protocol error")
    )]
    Protocol,
    #[cfg_attr(windows, allow(dead_code, reason = "Unix-only controller I/O error"))]
    Io,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only controller timeout error")
    )]
    Timeout,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only controller cancellation")
    )]
    Cancelled,
    #[cfg_attr(windows, allow(dead_code, reason = "Unix-only controller exit error"))]
    Exit,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only controller cleanup error")
    )]
    Cleanup,
    #[cfg_attr(windows, allow(dead_code, reason = "Unix-only controller state error"))]
    State,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only controller worker error")
    )]
    Worker(ErrorCode),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Input => "FW_CONTROLLER_INPUT",
            Self::Unsupported => "FW_CONTROLLER_UNSUPPORTED",
            Self::Startup => "FW_CONTROLLER_STARTUP",
            Self::Protocol => "FW_CONTROLLER_PROTOCOL",
            Self::Io => "FW_CONTROLLER_IO",
            Self::Timeout => "FW_CONTROLLER_TIMEOUT",
            Self::Cancelled => "FW_CONTROLLER_CANCELLED",
            Self::Exit => "FW_CONTROLLER_EXIT",
            Self::Cleanup => "FW_CONTROLLER_CLEANUP",
            Self::State => "FW_CONTROLLER_STATE",
            Self::Worker(_) => "FW_CONTROLLER_WORKER",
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
#[derive(Clone, Copy)]
pub struct Timeouts {
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only controller startup budget")
    )]
    pub startup: Duration,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only controller overall budget")
    )]
    pub overall: Duration,
}
/// Transport evidence only, not body-schema approval or artifact publication authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupSignal {
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only process-group signal result")
    )]
    Delivered,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only process-group signal result")
    )]
    Absent,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only process-group signal result")
    )]
    PermissionUnconfirmed,
}
/// Leader has been reaped; group_signal is an attempt outcome, NEVER tree-gone proof.
pub struct Received {
    pub identity: Identity,
    pub output: Output,
    pub bytes: Zeroizing<Vec<u8>>,
    pub group_signal: GroupSignal,
}
impl fmt::Debug for Received {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FW_CONTROLLER_RESULT")
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use crate::firewall_migration::analysis_protocol::{
        self as frame, BodyLimit, BodyRole, Expected, Message, OutputSlot,
    };
    use sha2::{Digest, Sha256};
    use std::{
        fs::{File, OpenOptions},
        io::{self, Read, Write},
        os::{
            fd::{AsRawFd, FromRawFd, OwnedFd},
            unix::{fs::PermissionsExt, process::CommandExt},
        },
        process::{Child, Command, ExitStatus, Stdio},
        sync::atomic::Ordering,
        time::Instant,
    };
    const MODULE: &str = "ccie_sidecar.firewall_migration.analysis_worker";
    const QUANTUM: Duration = Duration::from_millis(25);
    struct Cancellation {
        external: Arc<AtomicBool>,
        observed: AtomicBool,
    }
    #[derive(Clone)]
    struct Budget {
        end: Instant,
        cancel: Arc<Cancellation>,
    }
    impl Budget {
        fn check(&self) -> Result<()> {
            if self.cancel.external.load(Ordering::Acquire) {
                self.cancel.observed.store(true, Ordering::Release);
            }
            if self.cancel.observed.load(Ordering::Acquire) {
                return Err(Error::Cancelled);
            }
            if Instant::now() >= self.end {
                return Err(Error::Timeout);
            }
            Ok(())
        }
        fn classify(&self, fallback: Error) -> Error {
            self.check().err().unwrap_or(fallback)
        }
        fn wait(&self, fd: libc::c_int, events: libc::c_short) -> io::Result<()> {
            loop {
                self.check()
                    .map_err(|_| io::Error::other("exchange stopped"))?;
                let left = self
                    .end
                    .saturating_duration_since(Instant::now())
                    .min(QUANTUM);
                let millis = left.as_millis().clamp(1, 25) as libc::c_int;
                let mut p = libc::pollfd {
                    fd,
                    events,
                    revents: 0,
                };
                let n = unsafe { libc::poll(&mut p, 1, millis) };
                if n < 0 {
                    let e = io::Error::last_os_error();
                    if e.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(e);
                }
                if n > 0 {
                    if p.revents & libc::POLLNVAL != 0 {
                        return Err(io::Error::other("invalid pipe"));
                    }
                    if p.revents & (events | libc::POLLHUP | libc::POLLERR) != 0 {
                        return Ok(());
                    }
                }
            }
        }
    }
    fn hash(bytes: &[u8], budget: &Budget) -> Result<String> {
        let mut digest = Sha256::new();
        for chunk in bytes.chunks(65536) {
            budget.check()?;
            digest.update(chunk);
        }
        budget.check()?;
        Ok(hex::encode(digest.finalize()))
    }
    struct Pipe {
        file: File,
        budget: Budget,
    }
    impl Pipe {
        fn new(file: File, budget: Budget) -> Result<Self> {
            let fd = file.as_raw_fd();
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
            {
                return Err(Error::Io);
            }
            Ok(Self { file, budget })
        }
    }
    impl Read for Pipe {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            loop {
                self.budget.wait(self.file.as_raw_fd(), libc::POLLIN)?;
                match self.file.read(bytes) {
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                        ) =>
                    {
                        continue
                    }
                    result => return result,
                }
            }
        }
    }
    impl Write for Pipe {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            loop {
                self.budget.wait(self.file.as_raw_fd(), libc::POLLOUT)?;
                match self.file.write(bytes) {
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                        ) =>
                    {
                        continue
                    }
                    result => return result,
                }
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            self.budget
                .check()
                .map_err(|_| io::Error::other("exchange stopped"))
        }
    }
    fn above_stdio(file: File) -> io::Result<File> {
        let fd = file.as_raw_fd();
        if fd < 3 {
            let duplicate = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
            if duplicate < 0 {
                return Err(io::Error::last_os_error());
            }
            return Ok(unsafe { File::from_raw_fd(duplicate) });
        }
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(file)
    }
    fn private_pipe() -> io::Result<(File, File)> {
        let (read, write) = io::pipe()?;
        Ok((
            above_stdio(File::from(OwnedFd::from(read)))?,
            above_stdio(File::from(OwnedFd::from(write)))?,
        ))
    }
    // Same ownership order as Courses: never try_wait/reap a leader before group cleanup.
    struct OwnedChild {
        child: Child,
        unreaped: bool,
    }
    struct Terminated {
        status: ExitStatus,
        group_signal: GroupSignal,
    }
    impl OwnedChild {
        fn observe(&mut self) -> Result<bool> {
            if !self.unreaped {
                return Err(Error::Cleanup);
            }
            loop {
                let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
                let n = unsafe {
                    libc::waitid(
                        libc::P_PID,
                        self.child.id(),
                        &mut info,
                        libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                    )
                };
                if n == 0 {
                    return Ok(unsafe { info.si_pid() } != 0);
                }
                let e = io::Error::last_os_error();
                if e.raw_os_error() == Some(libc::ECHILD) {
                    self.unreaped = false;
                    return Err(Error::Cleanup);
                }
                if e.kind() != io::ErrorKind::Interrupted {
                    return Err(Error::Cleanup);
                }
            }
        }
        fn wait_exit(&mut self, budget: &Budget) -> Result<()> {
            loop {
                budget.check()?;
                if self.observe()? {
                    return Ok(());
                }
                std::thread::sleep(self.end_pause(budget));
            }
        }
        fn end_pause(&self, b: &Budget) -> Duration {
            b.end.saturating_duration_since(Instant::now()).min(QUANTUM)
        }
        fn terminate(&mut self) -> Result<Terminated> {
            // Verify child ownership even on protocol-error/drop paths. ECHILD means
            // somebody else reaped it: never signal a stale/reused PID/PGID.
            self.observe()?;
            let killed = unsafe { libc::kill(-(self.child.id() as i32), libc::SIGKILL) };
            let errno = if killed < 0 {
                io::Error::last_os_error().raw_os_error()
            } else {
                None
            };
            // EPERM occurs for a Darwin zombie-only group but MAY also indicate
            // live unsignalable members. Never promote it to verified tree cleanup.
            let signal = match (killed, errno) {
                (0, _) => Some(GroupSignal::Delivered),
                (_, Some(libc::ESRCH)) => Some(GroupSignal::Absent),
                (_, Some(libc::EPERM)) => Some(GroupSignal::PermissionUnconfirmed),
                _ => None,
            };
            let _ = self.child.kill();
            let status = self.child.wait();
            if status.is_ok()
                || status.as_ref().err().and_then(|e| e.raw_os_error()) == Some(libc::ECHILD)
            {
                self.unreaped = false;
            }
            Ok(Terminated {
                status: status.map_err(|_| Error::Cleanup)?,
                group_signal: signal.ok_or(Error::Cleanup)?,
            })
        }
    }
    impl Drop for OwnedChild {
        fn drop(&mut self) {
            if self.unreaped {
                let _ = self.terminate();
            }
        }
    }

    // Only the two fixed private workers use these process/pipe primitives.
    fn spawn(
        python: &PathBuf,
        module: &'static str,
        startup: &Budget,
    ) -> Result<(OwnedChild, Pipe, Pipe, tempfile::TempDir)> {
        let cwd = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .map_err(|_| Error::Io)?;
        let (input_read, input_write) = private_pipe().map_err(|_| Error::Io)?;
        let (output_read, output_write) = private_pipe().map_err(|_| Error::Io)?;
        let null = OpenOptions::new()
            .write(true)
            .open("/dev/null")
            .and_then(above_stdio)
            .map_err(|_| Error::Io)?;
        let mut command = Command::new(python);
        command
            .args(["-I", "-B", "-u", "-m", module])
            .env_clear()
            .env("LC_ALL", "C")
            .current_dir(cwd.path())
            .stdin(Stdio::from(input_read))
            .stdout(Stdio::from(output_write))
            .stderr(Stdio::from(null))
            .process_group(0);
        startup.check()?;
        let child = command.spawn().map_err(|_| Error::Startup)?;
        let owned = OwnedChild {
            child,
            unreaped: true,
        };
        drop(command);
        Ok((
            owned,
            Pipe::new(input_write, startup.clone())?,
            Pipe::new(output_read, startup.clone())?,
            cwd,
        ))
    }

    /// Narrow FWR1-only access; not a configurable RPC/process launcher.
    pub(crate) struct ReviewTransport {
        owned: OwnedChild,
        input: Option<Pipe>,
        output: Pipe,
        budget: Budget,
        _cwd: tempfile::TempDir,
    }
    impl ReviewTransport {
        pub(crate) fn new(
            python: PathBuf,
            timeouts: Timeouts,
            cancel: Arc<AtomicBool>,
        ) -> Result<Self> {
            let controller = Controller::new(python)?;
            let now = Instant::now();
            if timeouts.startup.is_zero() || timeouts.overall.is_zero() {
                return Err(Error::Input);
            }
            let end = now.checked_add(timeouts.overall).ok_or(Error::Input)?;
            let budget = Budget {
                end,
                cancel: Arc::new(Cancellation {
                    external: cancel,
                    observed: AtomicBool::new(false),
                }),
            };
            let startup = Budget {
                end: now
                    .checked_add(timeouts.startup)
                    .ok_or(Error::Input)?
                    .min(end),
                ..budget.clone()
            };
            let (owned, input, output, cwd) = spawn(
                &controller.python,
                "ccie_sidecar.firewall_migration.review_worker",
                &startup,
            )?;
            Ok(Self {
                owned,
                input: Some(input),
                output,
                budget,
                _cwd: cwd,
            })
        }
        pub(crate) fn input(&mut self) -> Result<&mut dyn Write> {
            self.input
                .as_mut()
                .map(|p| p as &mut dyn Write)
                .ok_or(Error::State)
        }
        pub(crate) fn output(&mut self) -> &mut dyn Read {
            &mut self.output
        }
        pub(crate) fn ready(&mut self) -> Result<()> {
            self.output.budget.check()?;
            self.input.as_mut().ok_or(Error::State)?.budget = self.budget.clone();
            self.output.budget = self.budget.clone();
            self.budget.check()
        }
        pub(crate) fn close_input(&mut self) {
            self.input.take();
        }
        pub(crate) fn hash(&self, bytes: &[u8]) -> Result<String> {
            hash(bytes, &self.output.budget)
        }
        pub(crate) fn classify(&self, error: Error) -> Error {
            self.output.budget.classify(error)
        }
        pub(crate) fn finish(&mut self, success: bool) -> Result<GroupSignal> {
            frame::ensure_eof(&mut self.output).map_err(|_| self.classify(Error::Protocol))?;
            self.owned.wait_exit(&self.budget)?;
            let terminated = self.owned.terminate()?;
            self.budget.check()?;
            if if success {
                terminated.status.code() != Some(0)
            } else {
                !terminated.status.code().is_some_and(|code| code != 0)
            } {
                return Err(Error::Exit);
            }
            Ok(terminated.group_signal)
        }
        pub(crate) fn cleanup_error(&mut self, error: Error) -> Error {
            let error = self.classify(error);
            if self.owned.unreaped && self.owned.terminate().is_err() {
                Error::Cleanup
            } else {
                error
            }
        }
    }

    pub struct Controller {
        python: PathBuf,
    }
    impl Controller {
        /// NATIVE-ONLY configuration: caller attests trusted binary, venv/package
        /// and ancestor ownership. These basic checks are NOT package/owner attestation.
        /// Preserve the venv launcher; never take this path from IPC/source/worker data.
        pub fn new(trusted_python: PathBuf) -> Result<Self> {
            if !trusted_python.is_absolute() {
                return Err(Error::Input);
            }
            let meta = trusted_python.metadata().map_err(|_| Error::Input)?;
            if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
                return Err(Error::Input);
            }
            Ok(Self {
                python: trusted_python,
            })
        }
        pub fn begin(
            &self,
            identity: &Identity,
            hello: Hello,
            source: &[u8],
            inputs: Option<&[u8]>,
            timeouts: Timeouts,
            cancel: Arc<AtomicBool>,
        ) -> Result<Session> {
            let now = Instant::now();
            if timeouts.startup.is_zero() || timeouts.overall.is_zero() {
                return Err(Error::Input);
            }
            let end = now.checked_add(timeouts.overall).ok_or(Error::Input)?;
            let startup_end = now
                .checked_add(timeouts.startup)
                .ok_or(Error::Input)?
                .min(end);
            let cancellation = Arc::new(Cancellation {
                external: cancel,
                observed: AtomicBool::new(false),
            });
            let budget = Budget {
                end,
                cancel: cancellation,
            };
            let startup = Budget {
                end: startup_end,
                ..budget.clone()
            };
            startup.check()?;
            let message = Message::Hello(hello);
            let encoded = frame::encode_control(identity, &message).map_err(|_| Error::Input)?;
            let Message::Hello(hello) = message else {
                return Err(Error::Input);
            };
            if hello.source.byte_length != source.len() as u64
                || hash(source, &startup)? != hello.source.sha256
            {
                return Err(Error::Input);
            }
            match (&hello.analysis_inputs, inputs) {
                (None, None) => (),
                (Some(reference), Some(bytes)) if reference.byte_length == bytes.len() as u64 => {
                    if hash(bytes, &startup)? != reference.sha256 {
                        return Err(Error::Input);
                    }
                }
                _ => return Err(Error::Input),
            }
            startup.check()?;
            let (owned, mut input, mut output, cwd) = spawn(&self.python, MODULE, &startup)?;
            frame::write_json_frame(&mut input, &encoded)
                .map_err(|_| startup.classify(Error::Startup))?;
            frame::read_control(&mut output, identity, Expected::Ready).map_err(|e| {
                startup.classify(if matches!(e, frame::Error::Io | frame::Error::Truncated) {
                    Error::Startup
                } else {
                    Error::Protocol
                })
            })?;
            startup.check()?;
            input.budget = budget.clone();
            output.budget = budget.clone();
            frame::write_body(
                &mut input,
                BodyLimit::new(BodyRole::Source, hello.source.byte_length)
                    .map_err(|_| Error::Input)?,
                source,
            )
            .map_err(|_| budget.classify(Error::Protocol))?;
            if let Some(bytes) = inputs {
                frame::write_body(
                    &mut input,
                    BodyLimit::new(BodyRole::AnalysisInputs, bytes.len() as u64)
                        .map_err(|_| Error::Input)?,
                    bytes,
                )
                .map_err(|_| budget.classify(Error::Protocol))?;
            }
            drop(input); // Required EOF before worker parses. No cancellation messages on stdin.
            budget.check()?;
            Ok(Session {
                owned,
                output,
                budget,
                identity: identity.clone(),
                slot: hello.output_slot,
                header: None,
                failed: false,
                _cwd: cwd,
            })
        }
    }
    /// Owns the child until successful cleanup or Drop; waiting for native caller
    /// admission spends the SAME wall budget. Never store source/plaintext in tempfiles.
    pub struct Session {
        owned: OwnedChild,
        output: Pipe,
        budget: Budget,
        identity: Identity,
        slot: OutputSlot,
        header: Option<Output>,
        failed: bool,
        _cwd: tempfile::TempDir,
    }
    impl Session {
        fn finish_exit(&mut self, success: bool) -> Result<GroupSignal> {
            frame::ensure_eof(&mut self.output)
                .map_err(|_| self.budget.classify(Error::Protocol))?;
            self.owned.wait_exit(&self.budget)?;
            let terminated = self.owned.terminate()?;
            self.budget.check()?;
            let code = terminated.status.code();
            let expected_exit = if success {
                code == Some(0)
            } else {
                code.is_some_and(|code| code != 0)
            };
            if !expected_exit {
                return Err(Error::Exit);
            }
            Ok(terminated.group_signal)
        }
        fn header_inner(&mut self) -> Result<Output> {
            self.budget.check()?;
            if self.failed || self.header.is_some() {
                return Err(Error::State);
            }
            match frame::read_control(
                &mut self.output,
                &self.identity,
                Expected::OutputOrError(&self.slot),
            )
            .map_err(|_| self.budget.classify(Error::Protocol))?
            {
                Message::Output(header) => {
                    self.budget.check()?;
                    self.header = Some(header.clone());
                    Ok(header)
                }
                Message::Error(code) => {
                    self.finish_exit(false)?;
                    Err(Error::Worker(code))
                }
                _ => Err(Error::Protocol),
            }
        }
        /// Returns the validated announcement WITHOUT reading B. Native caller must
        /// persist bootstrap slot admission before calling read_output.
        fn cleanup_error(&mut self, error: Error) -> Error {
            self.failed = true;
            if self.owned.unreaped && self.owned.terminate().is_err() {
                Error::Cleanup
            } else {
                error
            }
        }
        pub fn receive_header(&mut self) -> Result<Output> {
            self.header_inner().map_err(|e| self.cleanup_error(e))
        }
        /// Transport evidence ONLY: byte hash, completion, EOF, leader exit/reap
        /// and explicit group-signal outcome, NEVER verified universal tree cleanup.
        pub fn read_output(mut self) -> Result<Received> {
            self.read_inner().map_err(|e| self.cleanup_error(e))
        }
        fn read_inner(&mut self) -> Result<Received> {
            self.budget.check()?;
            if self.failed {
                return Err(Error::State);
            }
            let header = self.header.take().ok_or(Error::State)?;
            let bytes = frame::read_body(
                &mut self.output,
                BodyLimit::new(BodyRole::Output, header.byte_length)
                    .map_err(|_| Error::Protocol)?,
            )
            .map_err(|_| self.budget.classify(Error::Protocol))?;
            if hash(&bytes, &self.budget)? != header.sha256 {
                return Err(Error::Protocol);
            }
            frame::read_control(
                &mut self.output,
                &self.identity,
                Expected::Completed(&header.sha256),
            )
            .map_err(|_| self.budget.classify(Error::Protocol))?;
            let group_signal = self.finish_exit(true)?;
            Ok(Received {
                identity: self.identity.clone(),
                output: header,
                bytes,
                group_signal,
            })
        }
    }
}
#[cfg(unix)]
pub use unix::Controller;
#[cfg(unix)]
pub(super) use unix::ReviewTransport;
#[cfg(all(test, unix))]
#[allow(
    unused_imports,
    reason = "Named Session export is used by the standalone controller harness"
)]
pub use unix::Session;
#[cfg(not(unix))]
pub struct Controller;
#[cfg(not(unix))]
pub struct Session;
#[cfg(not(unix))]
impl Controller {
    pub fn new(_: PathBuf) -> Result<Self> {
        Err(Error::Unsupported)
    }
    pub fn begin(
        &self,
        _: &Identity,
        _: Hello,
        _: &[u8],
        _: Option<&[u8]>,
        _: Timeouts,
        _: Arc<AtomicBool>,
    ) -> Result<Session> {
        Err(Error::Unsupported)
    }
}
#[cfg(not(unix))]
impl Session {
    pub fn receive_header(&mut self) -> Result<Output> {
        Err(Error::Unsupported)
    }
    pub fn read_output(self) -> Result<Received> {
        Err(Error::Unsupported)
    }
}
