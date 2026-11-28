//! Content-addressed assets. Callers supply open regular files, never output paths.
//! Non-Unix platforms explicitly return Unsupported until anchored storage exists.
//! Crash-orphaned .stage-* entries are never assets; recovery verifies saved metadata.
use std::fs::File;
use std::io;
use std::path::Path;

pub const MAX_ARTIFACT_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub sha256: String,
    pub bytes: u64,
}

pub struct ArtifactStore {
    #[cfg(unix)]
    root: File,
}

#[cfg(unix)]
fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(unix)]
mod unix {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::ffi::CString;
    use std::fs::OpenOptions;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::OpenOptionsExt;

    struct Stage<'a> {
        root: &'a File,
        name: CString,
    }

    impl Drop for Stage<'_> {
        fn drop(&mut self) {
            // The name is generated internally and is always one component.
            unsafe { libc::unlinkat(self.root.as_raw_fd(), self.name.as_ptr(), 0) };
        }
    }

    fn open_at(root: &File, name: &CString, flags: i32) -> io::Result<File> {
        // Both directory and single-component name remain alive across the syscall.
        let fd = unsafe {
            libc::openat(
                root.as_raw_fd(),
                name.as_ptr(),
                flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
                0o600,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // openat returned a new owned descriptor.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    fn name(artifact: &Artifact) -> io::Result<CString> {
        if artifact.bytes > MAX_ARTIFACT_BYTES
            || artifact.sha256.len() != 64
            || !artifact
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(invalid("Invalid artifact metadata"));
        }
        Ok(CString::new(artifact.sha256.as_str()).expect("Validated hex"))
    }

    impl ArtifactStore {
        /// Root is trusted application configuration, not imported/worker input.
        pub fn new(root: impl AsRef<Path>) -> io::Result<Self> {
            std::fs::create_dir_all(root.as_ref())?;
            Ok(Self {
                root: OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
                    .open(root)?,
            })
        }

        /// Publishes the complete regular file from offset zero, not its current cursor.
        pub fn publish(
            &self,
            mut source: File,
            expected_bytes: u64,
            expected_sha256: &str,
        ) -> io::Result<Artifact> {
            let artifact = Artifact {
                sha256: expected_sha256.into(),
                bytes: expected_bytes,
            };
            let final_name = name(&artifact)?;
            let metadata = source.metadata()?;
            if !metadata.is_file() || metadata.len() != expected_bytes {
                return Err(invalid(
                    "Source must be a regular file of the expected size",
                ));
            }
            source.seek(SeekFrom::Start(0))?;
            let stage_name = CString::new(format!(".stage-{}", uuid::Uuid::new_v4())).unwrap();
            let mut file = open_at(
                &self.root,
                &stage_name,
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
            )?;
            let stage = Stage {
                root: &self.root,
                name: stage_name,
            };
            let mut hash = Sha256::new();
            let mut count = 0;
            let mut buffer = [0; 65536];
            loop {
                let limit = buffer.len().min((expected_bytes - count + 1) as usize);
                let read = source.read(&mut buffer[..limit])?;
                if read == 0 {
                    break;
                }
                count += read as u64;
                if count > expected_bytes {
                    return Err(invalid("Artifact size mismatch"));
                }
                file.write_all(&buffer[..read])?;
                hash.update(&buffer[..read]);
            }
            if count != expected_bytes || hex::encode(hash.finalize()) != artifact.sha256 {
                return Err(invalid("Artifact size or checksum mismatch"));
            }
            file.sync_all()?;
            // linkat atomically publishes without replacing any existing entry.
            let result = unsafe {
                libc::linkat(
                    self.root.as_raw_fd(),
                    stage.name.as_ptr(),
                    self.root.as_raw_fd(),
                    final_name.as_ptr(),
                    0,
                )
            };
            if result < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::AlreadyExists {
                    return Err(error);
                }
                self.verify(&artifact)?;
            }
            self.root.sync_all()?;
            Ok(artifact)
        }

        pub fn open(&self, artifact: &Artifact) -> io::Result<File> {
            let mut file = open_at(&self.root, &name(artifact)?, libc::O_RDONLY)?;
            let metadata = file.metadata()?;
            if !metadata.is_file() || metadata.len() != artifact.bytes {
                return Err(invalid("Artifact size mismatch"));
            }
            let mut hash = Sha256::new();
            let mut count = 0;
            let mut buffer = [0; 65536];
            loop {
                let limit = buffer.len().min((artifact.bytes - count + 1) as usize);
                let read = file.read(&mut buffer[..limit])?;
                if read == 0 {
                    break;
                }
                count += read as u64;
                if count > artifact.bytes {
                    return Err(invalid("Artifact size mismatch"));
                }
                hash.update(&buffer[..read]);
            }
            if count != artifact.bytes || hex::encode(hash.finalize()) != artifact.sha256 {
                return Err(invalid("Artifact size or checksum mismatch"));
            }
            file.seek(SeekFrom::Start(0))?;
            Ok(file)
        }

        pub fn verify(&self, artifact: &Artifact) -> io::Result<()> {
            self.open(artifact).map(|_| ())
        }
    }
}

#[cfg(not(unix))]
impl ArtifactStore {
    pub fn new(_: impl AsRef<Path>) -> io::Result<Self> {
        Err(Self::unsupported())
    }
    pub fn publish(&self, _: File, _: u64, _: &str) -> io::Result<Artifact> {
        Err(Self::unsupported())
    }
    pub fn open(&self, _: &Artifact) -> io::Result<File> {
        Err(Self::unsupported())
    }
    pub fn verify(&self, _: &Artifact) -> io::Result<()> {
        Err(Self::unsupported())
    }
    fn unsupported() -> io::Error {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "Anchored artifact storage requires Unix",
        )
    }
}
