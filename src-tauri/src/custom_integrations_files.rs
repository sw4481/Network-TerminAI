//! Native-only, integration-scoped capabilities. Paths and file contents never enter descriptors.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
};

const TTL: Duration = Duration::from_secs(300);
const MAX_FILES_PER_INTEGRATION: usize = 8;
const MAX_FILES: usize = 64;
const MAX_RESULTS: usize = 8;

#[derive(Clone, Debug, Serialize)]
pub struct FileHandle {
    pub id: String,
    pub filename: String,
    pub sha256: String,
    pub size: u64,
    pub expires_at_ms: u64,
}
struct Selected {
    metadata: FileHandle,
    source: PathBuf,
    owner: ReadBinding,
    expires: Instant,
}
struct Response {
    owner: ReadBinding,
    bytes: Zeroizing<Vec<u8>>,
    content_type: String,
    sha256: String,
    expires: Instant,
}
#[derive(Default)]
pub(crate) struct Store {
    selected: HashMap<String, Selected>,
    responses: HashMap<String, Response>,
}
impl Store {
    fn prune(&mut self, runtime: &Runtime) {
        let now = Instant::now();
        self.selected
            .retain(|_, file| file.expires > now && runtime.validate_binding(&file.owner).is_ok());
        self.responses
            .retain(|_, file| file.expires > now && runtime.validate_binding(&file.owner).is_ok());
    }
}
pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn read_selected(path: &Path) -> Result<Zeroizing<Vec<u8>>, String> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|_| "Selected file is unavailable; select it again")?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("Select a regular file, not a link or device".into());
    }
    if metadata.len() > serialization::MAX_REQUEST as u64 {
        return Err("Selected file exceeds 256 KiB".into());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options
        .open(path)
        .map_err(|_| "Selected file could not be opened")?;
    if !file
        .metadata()
        .map_err(|_| "Selected file metadata is unavailable")?
        .is_file()
    {
        return Err("Selected file is not a regular file".into());
    }
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(serialization::MAX_REQUEST as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Selected file could not be read")?;
    if bytes.len() > serialization::MAX_REQUEST {
        return Err("Selected file exceeds 256 KiB".into());
    }
    Ok(bytes)
}
impl Runtime {
    /// Trusted native picker adapter only. Never expose this path-taking API as model/IPC arguments.
    pub fn stage_selected_file(
        &self,
        integration_id: &str,
        native_path: &Path,
    ) -> Result<FileHandle, String> {
        let owner = self.bind(integration_id)?;
        let filename = native_path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty() && s.len() <= 240 && !s.chars().any(char::is_control))
            .ok_or("Selected file needs a bounded display filename")?
            .to_owned();
        let bytes = read_selected(native_path)?;
        let metadata = FileHandle {
            id: format!("native-file-{}", uuid::Uuid::new_v4()),
            filename,
            sha256: digest(&bytes),
            size: bytes.len() as u64,
            expires_at_ms: SystemTime::now()
                .checked_add(TTL)
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
        };
        self.validate_binding(&owner)?;
        // ponytail: bounded native picker store; per-integration locks if attachment concurrency warrants it.
        let mut store = self.files.lock();
        store.prune(self);
        if store.selected.len() >= MAX_FILES
            || store
                .selected
                .values()
                .filter(|f| f.owner.id == integration_id)
                .count()
                >= MAX_FILES_PER_INTEGRATION
        {
            return Err("Native file handle limit reached; remove an attachment first".into());
        }
        store.selected.insert(
            metadata.id.clone(),
            Selected {
                metadata: metadata.clone(),
                source: native_path.to_owned(),
                owner,
                expires: Instant::now() + TTL,
            },
        );
        Ok(metadata)
    }
    pub fn list_files(&self, integration_id: &str) -> Result<Vec<FileHandle>, String> {
        let binding = self.bind(integration_id)?;
        let mut store = self.files.lock();
        store.prune(self);
        let mut result = store
            .selected
            .values()
            .filter(|f| {
                f.owner.id == integration_id
                    && f.owner.stamp == binding.stamp
                    && f.owner.revocation_epoch == binding.revocation_epoch
            })
            .map(|f| f.metadata.clone())
            .collect::<Vec<_>>();
        result.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(result)
    }
    pub fn remove_file(&self, integration_id: &str, handle_id: &str) -> Result<(), String> {
        self.bind(integration_id)?;
        let mut store = self.files.lock();
        store.prune(self);
        if store
            .selected
            .get(handle_id)
            .is_none_or(|f| f.owner.id != integration_id)
        {
            return Err("Native file handle is unavailable for this integration".into());
        }
        store.selected.remove(handle_id);
        Ok(())
    }
    pub(super) fn file_bytes(
        &self,
        binding: &ReadBinding,
        handle_id: &str,
    ) -> Result<(FileHandle, Zeroizing<Vec<u8>>), String> {
        self.validate_binding(binding)?;
        let mut store = self.files.lock();
        store.prune(self);
        let selected = store
            .selected
            .get(handle_id)
            .filter(|f| {
                f.owner.id == binding.id
                    && f.owner.stamp == binding.stamp
                    && f.owner.revocation_epoch == binding.revocation_epoch
            })
            .ok_or("Native file handle is unavailable, expired or not owned by this integration")?;
        self.validate_binding(&selected.owner)?;
        let bytes = read_selected(&selected.source)?;
        if bytes.len() as u64 != selected.metadata.size
            || digest(&bytes) != selected.metadata.sha256
        {
            return Err(
                "Selected file content changed; select it again and request a new decision".into(),
            );
        }
        Ok((selected.metadata.clone(), bytes))
    }
    pub(super) fn verify_files(
        &self,
        binding: Option<&ReadBinding>,
        files: &[FileHandle],
    ) -> Result<(), String> {
        for file in files {
            let binding = binding.ok_or("File uploads require a native run and exact approval")?;
            let (current, _) = self.file_bytes(binding, &file.id)?;
            if current.sha256 != file.sha256 || current.size != file.size {
                return Err("Selected file changed after review; request a new decision".into());
            }
        }
        Ok(())
    }
    pub(super) fn keep_response(
        &self,
        binding: &ReadBinding,
        bytes: Zeroizing<Vec<u8>>,
        content_type: String,
    ) -> Result<Value, String> {
        self.validate_binding(binding)?;
        let handle_id = format!("native-result-{}", uuid::Uuid::new_v4());
        let sha256 = digest(&bytes);
        let size = bytes.len();
        let mut store = self.files.lock();
        store.prune(self);
        if store.responses.len() >= MAX_RESULTS {
            return Err("Native binary response handle limit reached; wait for expiry before another request".into());
        }
        let result = json!({"type":"binary","content_type":content_type,"size":size,"sha256":sha256,"handle_id":handle_id});
        store.responses.insert(
            handle_id,
            Response {
                owner: binding.clone(),
                bytes,
                content_type,
                sha256,
                expires: Instant::now() + TTL,
            },
        );
        Ok(result)
    }
    /// Explicit user-view action only. No destination is accepted and nothing is written/executed.
    pub fn response_content(&self, integration_id: &str, handle_id: &str) -> Result<Value, String> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        let binding = self.bind(integration_id)?;
        let mut store = self.files.lock();
        store.prune(self);
        let response = store
            .responses
            .get(handle_id)
            .filter(|r| {
                r.owner.id == integration_id
                    && r.owner.stamp == binding.stamp
                    && r.owner.revocation_epoch == binding.revocation_epoch
            })
            .ok_or("Native response handle is unavailable for this integration")?;
        self.validate_binding(&response.owner)?;
        Ok(
            json!({"base64":STANDARD.encode(response.bytes.as_slice()),"content_type":response.content_type,"size":response.bytes.len(),"sha256":response.sha256,"handle_id":handle_id}),
        )
    }
}
