//! Native-only selected-source intake. No chooser, IPC, source authentication or job start.
#[cfg(unix)]
use crate::firewall_migration::{service::Publication, store::Owner};
use crate::{
    firewall_migration::{files, runtime_lease::Lease, service::Service, store::Store},
    vault::VaultLock,
};
use parking_lot::Mutex;
use rusqlite::Connection;
#[cfg(unix)]
use sha2::{Digest, Sha256};
use std::{
    fmt,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
#[cfg(unix)]
use zeroize::Zeroizing;

#[cfg_attr(
    windows,
    allow(dead_code, reason = "Source limit for Unix-only intake")
)]
const MAX_SOURCE_BYTES: u64 = 268_435_412;
#[cfg_attr(windows, allow(dead_code, reason = "Read chunk for Unix-only intake"))]
const CHUNK: usize = 64 * 1024;

/// Native callback grant only. Not Clone/Deserialize/Debug; never construct from IPC data.
/// The future trusted-window Rust chooser callback is the issuer, not a path/schema check.
pub struct SelectedSource {
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Selected path for Unix-only intake")
    )]
    path: PathBuf,
}
impl SelectedSource {
    // Unmounted until the separately reviewed native chooser callback exists.
    #[allow(dead_code)]
    pub(crate) fn from_native_selection(path: PathBuf) -> Self {
        Self { path }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Error {
    #[cfg_attr(
        unix,
        allow(
            dead_code,
            reason = "Non-Unix source intake reports unsupported platform"
        )
    )]
    Unsupported,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only source intake cancellation")
    )]
    Cancelled,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only source intake file error")
    )]
    File,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only source intake size error")
    )]
    TooLarge,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only source intake change error")
    )]
    Changed,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only source intake text error")
    )]
    Text,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only source intake envelope error")
    )]
    Envelope,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only source intake vault error")
    )]
    Locked,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only source intake metadata error")
    )]
    Metadata,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Unix-only source intake storage error")
    )]
    Storage,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unsupported => "FW_INTAKE_UNSUPPORTED",
            Self::Cancelled => "FW_INTAKE_CANCELLED",
            Self::File => "FW_INTAKE_FILE",
            Self::TooLarge => "FW_INTAKE_TOO_LARGE",
            Self::Changed => "FW_INTAKE_CHANGED",
            Self::Text => "FW_INTAKE_TEXT",
            Self::Envelope => "FW_INTAKE_ENVELOPE",
            Self::Locked => "FW_INTAKE_LOCKED",
            Self::Metadata => "FW_INTAKE_METADATA",
            Self::Storage => "FW_INTAKE_STORAGE",
        })
    }
}
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for Error {}

/// Protected byte-container receipt, NOT a complete/effective/authentic SourceSnapshot.
pub struct ImportedSource {
    project_id: String,
    snapshot_id: String,
    artifact_id: String,
    sha256: String,
    byte_length: u64,
}
impl fmt::Debug for ImportedSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FW_INTAKE_IMPORTED")
    }
}
impl ImportedSource {
    pub fn project_id(&self) -> &str {
        &self.project_id
    }
    pub fn snapshot_id(&self) -> &str {
        &self.snapshot_id
    }
    #[allow(
        dead_code,
        reason = "Retained imported-source metadata accessor for explicit callers"
    )]
    pub fn artifact_id(&self) -> &str {
        &self.artifact_id
    }
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
    pub fn byte_length(&self) -> u64 {
        self.byte_length
    }
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "Cancellation for Unix-only intake")
)]
fn cancelled(cancel: &AtomicBool) -> Result<(), Error> {
    if cancel.load(Ordering::Acquire) {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}
#[cfg_attr(
    windows,
    allow(dead_code, reason = "Service errors for Unix-only intake")
)]
fn service_error(error: crate::firewall_migration::service::Error) -> Error {
    use crate::firewall_migration::service::Error as E;
    match error {
        E::Cancelled => Error::Cancelled,
        E::Locked => Error::Locked,
        _ => Error::Storage,
    }
}
#[cfg(test)]
type Hook = Box<dyn Fn(&str, usize) + Send + Sync>;

#[cfg(test)]
#[path = "intake_thread_safety_tests.rs"]
mod intake_thread_safety_tests;

pub struct Intake {
    #[cfg_attr(windows, allow(dead_code, reason = "Native DB for Unix-only intake"))]
    db: Arc<Mutex<Connection>>,
    #[cfg_attr(windows, allow(dead_code, reason = "Repository for Unix-only intake"))]
    repo: Store,
    #[cfg_attr(windows, allow(dead_code, reason = "Publication for Unix-only intake"))]
    service: Service,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Vault authority for Unix-only intake")
    )]
    vault: Arc<VaultLock>,
    // Native caller pins the matching DB/profile. Lease alone grants no source/approval authority.
    _lease: Arc<Lease>,
    #[cfg(test)]
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Observation hook for Unix-only intake")
    )]
    pub(crate) hook: Option<Hook>,
}
impl Intake {
    /// Already migrated native DB (V0041/110/111/112, FK ON), validated files root,
    /// SAME live application VaultLock, matching native lease; no fallback lock/key/profile.
    pub fn new(
        db: Arc<Mutex<Connection>>,
        blobs: files::Store,
        vault: Arc<VaultLock>,
        lease: Arc<Lease>,
    ) -> Result<Self, Error> {
        #[cfg(not(unix))]
        {
            let _ = (db, blobs, vault, lease);
            Err(Error::Unsupported)
        }
        #[cfg(unix)]
        {
            let repo = Store::new(db.clone()).map_err(|_| Error::Metadata)?;
            let service = Service::new(repo.clone(), blobs, vault.clone());
            Ok(Self {
                db,
                repo,
                service,
                vault,
                _lease: lease,
                #[cfg(test)]
                hook: None,
            })
        }
    }
    #[cfg_attr(windows, allow(dead_code, reason = "Observation for Unix-only intake"))]
    fn observe(&self, stage: &str, count: usize) {
        #[cfg(test)]
        if let Some(hook) = &self.hook {
            hook(stage, count);
        }
        let _ = (stage, count);
    }
    #[cfg(unix)]
    fn read(
        &self,
        selected: SelectedSource,
        cancel: &AtomicBool,
    ) -> Result<Zeroizing<Vec<u8>>, Error> {
        use std::{
            fs::{self, OpenOptions},
            io::Read,
            os::unix::fs::{MetadataExt, OpenOptionsExt},
        };
        cancelled(cancel)?;
        let before = fs::symlink_metadata(&selected.path).map_err(|_| Error::File)?;
        if !before.is_file() {
            return Err(Error::File);
        }
        if before.len() > MAX_SOURCE_BYTES {
            return Err(Error::TooLarge);
        }
        self.observe("before_open", 0);
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(&selected.path)
            .map_err(|_| Error::File)?;
        let pinned = file.metadata().map_err(|_| Error::File)?;
        if !pinned.is_file() {
            return Err(Error::File);
        }
        if pinned.len() > MAX_SOURCE_BYTES {
            return Err(Error::TooLarge);
        }
        fn same(a: &fs::Metadata, b: &fs::Metadata) -> bool {
            a.dev() == b.dev()
                && a.ino() == b.ino()
                && a.len() == b.len()
                && a.mtime() == b.mtime()
                && a.mtime_nsec() == b.mtime_nsec()
        }
        if !same(&before, &pinned) {
            return Err(Error::Changed);
        }
        let mut bytes = Zeroizing::new(Vec::new());
        let mut chunk = Zeroizing::new([0u8; CHUNK]);
        loop {
            self.observe("before_read", bytes.len());
            cancelled(cancel)?;
            // Read at most one byte beyond the fixed bound, even if the source grows.
            let nmax = CHUNK.min((MAX_SOURCE_BYTES - bytes.len() as u64 + 1) as usize);
            let n = match file.read(&mut chunk[..nmax]) {
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(Error::File),
            };
            if bytes.len() as u64 + n as u64 > MAX_SOURCE_BYTES {
                return Err(Error::TooLarge);
            }
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..n]);
            self.observe("chunk", bytes.len());
        }
        cancelled(cancel)?;
        let after = file.metadata().map_err(|_| Error::File)?;
        if !same(&pinned, &after) || after.len() != bytes.len() as u64 {
            return Err(Error::Changed);
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| Error::Text)?;
        if text.trim().is_empty() || bytes.contains(&0) {
            return Err(Error::Text);
        }
        Ok(bytes)
    }
    /// None means dismissed, with no DB/key/file work. Errors after project creation
    /// retain all references/evidence; no deletion, rollback, reforge or unpin is attempted.
    pub fn import(
        &self,
        selection: Option<SelectedSource>,
        envelope_id: &str,
        cancel: &AtomicBool,
    ) -> Result<Option<ImportedSource>, Error> {
        #[cfg(not(unix))]
        {
            let _ = (selection, envelope_id, cancel);
            Err(Error::Unsupported)
        }
        #[cfg(unix)]
        {
            let Some(selected) = selection else {
                return Ok(None);
            };
            let bytes = self.read(selected, cancel)?;
            let sha256 = hex::encode(Sha256::digest(&bytes));
            let byte_length = bytes.len() as u64;
            self.observe("before_create", bytes.len());
            cancelled(cancel)?;
            // Exact existing native Envelope ID; vault IDs are NOT FW identifier syntax.
            // Read metadata only, never key material. Existing root-key format is version 1.
            let exists: bool = self
                .db
                .lock()
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM vault_envelopes WHERE id=?1)",
                    [envelope_id],
                    |r| r.get(0),
                )
                .map_err(|_| Error::Metadata)?;
            if !exists {
                return Err(Error::Envelope);
            }
            if self.vault.with_key(envelope_id, |_| ()).is_none() {
                return Err(Error::Locked);
            }
            let receipt = ImportedSource {
                project_id: uuid::Uuid::new_v4().simple().to_string(),
                snapshot_id: uuid::Uuid::new_v4().simple().to_string(),
                artifact_id: uuid::Uuid::new_v4().simple().to_string(),
                sha256,
                byte_length,
            };
            cancelled(cancel)?;
            self.repo
                .create_project(&receipt.project_id, envelope_id, 1)
                .map_err(|_| Error::Metadata)?;
            self.observe("created", 0);
            cancelled(cancel)?;
            self.repo
                .reserve_owner(&receipt.project_id, &receipt.snapshot_id, Owner::Snapshot)
                .map_err(|_| Error::Metadata)?;
            let request = Publication {
                project_id: &receipt.project_id,
                artifact_id: &receipt.artifact_id,
                owner_kind: Owner::Snapshot,
                owner_id: &receipt.snapshot_id,
                format: "source_text",
                format_version: 1,
            };
            self.service
                .publish(&request, &bytes, None, cancel)
                .map_err(service_error)?;
            self.observe("published", 0);
            let verified = self
                .service
                .read(&receipt.project_id, &receipt.artifact_id, cancel)
                .map_err(service_error)?;
            if *verified != *bytes
                || hex::encode(Sha256::digest(&verified)) != receipt.sha256
                || verified.len() as u64 != byte_length
            {
                return Err(Error::Storage);
            }
            cancelled(cancel)?;
            self.repo
                .record_snapshot(
                    &receipt.project_id,
                    &receipt.snapshot_id,
                    &receipt.artifact_id,
                )
                .map_err(|_| Error::Metadata)?;
            Ok(Some(receipt))
        }
    }
}
