//! Ciphertext-only persistence; native authority, key lookup and metadata are separate.
use super::artifact::{self, Context};
#[cfg(unix)]
use crate::courses::artifacts::ArtifactStore;
use crate::courses::artifacts::{Artifact, MAX_ARTIFACT_BYTES};
use std::{fmt, path::Path};
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Root,
    Unsupported,
    Size,
    Descriptor,
    Missing,
    Storage,
    Codec(artifact::Error),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Root => "FW_STORAGE_ROOT",
            Self::Unsupported => "FW_STORAGE_UNSUPPORTED",
            Self::Size => "FW_STORAGE_SIZE",
            Self::Descriptor => "FW_STORAGE_DESCRIPTOR",
            Self::Missing => "FW_STORAGE_MISSING",
            Self::Storage => "FW_STORAGE_IO",
            Self::Codec(error) => return fmt::Display::fmt(error, f),
        })
    }
}
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for Error {}

/// Source plaintext fits only up to the blob ceiling minus the 44-byte envelope.
pub fn checked_envelope_len(ctx: &Context<'_>, plaintext_len: u64) -> Result<usize, Error> {
    if plaintext_len > MAX_ARTIFACT_BYTES - 44 {
        return Err(Error::Size);
    }
    artifact::checked_envelope_len(ctx, plaintext_len).map_err(|_| Error::Size)
}

pub struct Store {
    #[cfg(unix)]
    blobs: ArtifactStore,
    #[cfg(windows)]
    windows: windows::Backend,
}

#[cfg(windows)]
#[path = "files_windows.rs"]
mod windows;

#[cfg(unix)]
mod unix {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::fs::{DirBuilder, OpenOptions};
    use std::io::{Read, Write};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

    fn io_error(error: std::io::Error) -> Error {
        match error.kind() {
            std::io::ErrorKind::NotFound => Error::Missing,
            std::io::ErrorKind::Unsupported => Error::Unsupported,
            _ => Error::Storage,
        }
    }

    // Darwin ACL grants can override 0700. Unlike the media tool policy, storage
    // conservatively rejects every extended entry, including deny/inheritance entries.
    #[cfg(target_os = "macos")]
    fn reject_extended_acl(file: &std::fs::File) -> Result<(), Error> {
        use std::{ffi::c_void, os::fd::AsRawFd};
        unsafe extern "C" {
            fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut c_void;
            fn acl_get_entry(
                acl: *mut c_void,
                entry: libc::c_int,
                out: *mut *mut c_void,
            ) -> libc::c_int;
            fn acl_free(acl: *mut c_void) -> libc::c_int;
        }
        // Darwin ACL_TYPE_EXTENDED=0x100; ENOENT means no ACL on an existing fd.
        let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), 0x100) };
        if acl.is_null() {
            return if std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT) {
                Ok(())
            } else {
                Err(Error::Root)
            };
        }
        let mut entry = std::ptr::null_mut();
        let found = unsafe { acl_get_entry(acl, 0, &mut entry) };
        let error = std::io::Error::last_os_error().raw_os_error();
        // acl is owned by this call; entry is borrowed and is never dereferenced.
        unsafe { acl_free(acl) };
        if found != 0 && error == Some(libc::EINVAL) {
            Ok(()) // Darwin signals an empty ACL with EINVAL.
        } else {
            Err(Error::Root)
        }
    }

    impl Store {
        /// Trusted native, migration-only root. Parent must already exist and be trusted.
        /// Creates only the final directory; never repairs/chmods existing directories.
        pub fn new(root: impl AsRef<Path>) -> Result<Self, Error> {
            let root = root.as_ref();
            // A trailing slash/dot could otherwise bypass final-component O_NOFOLLOW.
            if !root.is_absolute()
                || root.as_os_str().as_encoded_bytes().ends_with(b"/")
                || root
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
                || root.as_os_str().as_encoded_bytes().ends_with(b"/.")
            {
                return Err(Error::Root);
            }
            // Existing ArtifactStore takes a trusted path, not an existing directory fd.
            // Require a private owned parent so other users cannot swap that path during
            // construction. Ancestors are trusted native configuration, never imported.
            let parent = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(root.parent().ok_or(Error::Root)?)
                .map_err(|_| Error::Root)?;
            let parent_meta = parent.metadata().map_err(|_| Error::Root)?;
            if parent_meta.uid() != unsafe { libc::geteuid() } || parent_meta.mode() & 0o077 != 0 {
                return Err(Error::Root);
            }
            #[cfg(target_os = "macos")]
            reject_extended_acl(&parent)?;
            match DirBuilder::new().mode(0o700).create(root) {
                Ok(()) => (),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(_) => return Err(Error::Root),
            }
            let directory = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(root)
                .map_err(|_| Error::Root)?;
            let metadata = directory.metadata().map_err(|_| Error::Root)?;
            if !metadata.is_dir()
                || metadata.uid() != unsafe { libc::geteuid() }
                || metadata.mode() & 0o077 != 0
            {
                return Err(Error::Root);
            }
            #[cfg(target_os = "macos")]
            reject_extended_acl(&directory)?;
            let blobs = ArtifactStore::new(root).map_err(io_error)?;
            let after = std::fs::symlink_metadata(root).map_err(|_| Error::Root)?;
            if !after.is_dir() || after.dev() != metadata.dev() || after.ino() != metadata.ino() {
                return Err(Error::Root);
            }
            // ArtifactStore retains its own anchored directory descriptor from here on.
            Ok(Self { blobs })
        }

        pub fn publish(
            &self,
            key: &Zeroizing<[u8; 32]>,
            ctx: &Context<'_>,
            plaintext: &[u8],
        ) -> Result<Artifact, Error> {
            let len = u64::try_from(plaintext.len()).map_err(|_| Error::Size)?;
            checked_envelope_len(ctx, len)?;
            // Complete encryption BEFORE creating any tempfile. Only ciphertext is staged.
            let encrypted = artifact::seal(key, ctx, plaintext).map_err(Error::Codec)?;
            let hash = hex::encode(Sha256::digest(&encrypted));
            let mut source = tempfile::tempfile().map_err(io_error)?;
            source.write_all(&encrypted).map_err(io_error)?;
            self.blobs
                .publish(source, encrypted.len() as u64, &hash)
                .map_err(io_error)
        }

        fn read_ciphertext(
            &self,
            ctx: &Context<'_>,
            descriptor: &Artifact,
        ) -> Result<Vec<u8>, Error> {
            let len = descriptor.bytes.checked_sub(44).ok_or(Error::Descriptor)?;
            let total = checked_envelope_len(ctx, len)?;
            if descriptor.sha256.len() != 64
                || !descriptor
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(Error::Descriptor);
            }
            // Existing store checks regular-file type, exact descriptor length and hash
            // using an O_NOFOLLOW descriptor before this bounded allocation.
            let mut file = self.blobs.open(descriptor).map_err(io_error)?;
            let mut encrypted = vec![0; total];
            file.read_exact(&mut encrypted).map_err(io_error)?;
            // One stack byte checks growth without growing the bounded payload allocation.
            let mut extra = [0];
            if file.read(&mut extra).map_err(io_error)? != 0
                || hex::encode(Sha256::digest(&encrypted)) != descriptor.sha256
            {
                return Err(Error::Descriptor);
            }
            Ok(encrypted)
        }

        /// Verifies ciphertext descriptor integrity only; NOT AEAD/context authority.
        #[cfg(test)]
        #[allow(
            dead_code,
            reason = "Descriptor verifier is exercised by the standalone files harness"
        )]
        pub fn verify(&self, ctx: &Context<'_>, descriptor: &Artifact) -> Result<(), Error> {
            self.read_ciphertext(ctx, descriptor).map(|_| ())
        }

        pub fn open(
            &self,
            key: &Zeroizing<[u8; 32]>,
            ctx: &Context<'_>,
            descriptor: &Artifact,
        ) -> Result<Zeroizing<Vec<u8>>, Error> {
            let encrypted = self.read_ciphertext(ctx, descriptor)?;
            artifact::open(key, ctx, &encrypted).map_err(Error::Codec)
        }
    }
}

#[cfg(not(any(unix, windows)))]
impl Store {
    pub fn new(_: impl AsRef<Path>) -> Result<Self, Error> {
        Err(Error::Unsupported)
    }
    pub fn publish(
        &self,
        _: &Zeroizing<[u8; 32]>,
        _: &Context<'_>,
        _: &[u8],
    ) -> Result<Artifact, Error> {
        Err(Error::Unsupported)
    }
    pub fn verify(&self, _: &Context<'_>, _: &Artifact) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    pub fn open(
        &self,
        _: &Zeroizing<[u8; 32]>,
        _: &Context<'_>,
        _: &Artifact,
    ) -> Result<Zeroizing<Vec<u8>>, Error> {
        Err(Error::Unsupported)
    }
}
