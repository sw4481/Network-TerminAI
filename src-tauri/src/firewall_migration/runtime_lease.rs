//! Native firewall-migration ownership; no database access or recovery.
use std::{fs::File, path::Path};

#[derive(Debug, PartialEq, Eq)]
pub enum LeaseError {
    #[cfg_attr(windows, allow(dead_code, reason = "Contention from Unix-only lease"))]
    Busy,
    Unsupported,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Acquisition failure of Unix-only lease")
    )]
    Unavailable,
}

impl std::fmt::Display for LeaseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Busy => "firewall migration ownership busy",
            Self::Unsupported => "firewall migration ownership unsupported",
            Self::Unavailable => "firewall migration ownership unavailable",
        })
    }
}
impl std::error::Error for LeaseError {}

/// Keep this guard (or an `Arc<Lease>`) alive for every authorized operation/task.
/// Dropping the final owner releases the lock, but never removes its inode.
/// This is not process-tree cleanup, approval, or evidence about persisted jobs.
pub struct Lease {
    _file: File,
}

impl std::fmt::Debug for Lease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Lease { .. }")
    }
}

impl Lease {
    /// `db_path` must be the existing, native-trusted application database path,
    /// in a native-trusted directory tree; never a frontend/source path grant.
    /// Canonical aliases share a companion. Hardlinked database names are not
    /// supported aliases. Same-UID malicious directory mutation is out of scope.
    /// Failure must disable later start/mutation, not interrupt another owner's jobs.
    pub fn acquire(db_path: &Path) -> Result<Self, LeaseError> {
        #[cfg(not(unix))]
        {
            let _ = db_path;
            Err(LeaseError::Unsupported)
        }
        #[cfg(unix)]
        {
            use std::{
                fs::OpenOptions,
                os::unix::fs::{MetadataExt, OpenOptionsExt},
            };
            let canonical = db_path
                .canonicalize()
                .map_err(|_| LeaseError::Unavailable)?;
            if !canonical
                .metadata()
                .map_err(|_| LeaseError::Unavailable)?
                .is_file()
            {
                return Err(LeaseError::Unavailable);
            }
            let mut path = canonical.into_os_string();
            path.push(".firewall-migration.lock");
            // No truncation, repair, unlink, or final-symlink following. NONBLOCK
            // prevents a hostile FIFO from hanging before descriptor validation.
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
                .open(path)
                .map_err(|_| LeaseError::Unavailable)?;
            let metadata = file.metadata().map_err(|_| LeaseError::Unavailable)?;
            // SAFETY: geteuid has no arguments or memory-safety preconditions.
            let uid = unsafe { libc::geteuid() };
            if !metadata.is_file()
                || metadata.nlink() != 1
                || metadata.uid() != uid
                || metadata.mode() & 0o7777 != 0o600
            {
                return Err(LeaseError::Unavailable);
            }
            file.try_lock().map_err(|error| match error {
                std::fs::TryLockError::WouldBlock => LeaseError::Busy,
                std::fs::TryLockError::Error(error) => {
                    if error.kind() == std::io::ErrorKind::Unsupported
                        || matches!(error.raw_os_error(), Some(code) if code == libc::ENOSYS || code == libc::EOPNOTSUPP)
                    {
                        LeaseError::Unsupported
                    } else {
                        LeaseError::Unavailable
                    }
                }
            })?;
            Ok(Self { _file: file })
        }
    }
}
