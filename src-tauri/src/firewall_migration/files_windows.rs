//! Windows v1: local NTFS, private protected ACLs, pinned ancestor/root handles.
//! Absolute paths here originate ONLY in trusted native configuration, never IPC.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    ffi::{c_void, OsStr},
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    mem::{size_of, zeroed},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr,
};
use windows_sys::Win32::{
    Foundation::{
        GetLastError, LocalFree, ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, ERROR_FILE_NOT_FOUND,
        ERROR_NO_TOKEN, ERROR_PATH_NOT_FOUND, GENERIC_READ, GENERIC_WRITE, HANDLE,
        INVALID_HANDLE_VALUE,
    },
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::Threading::{GetCurrentProcess, GetCurrentThread, OpenProcessToken, OpenThreadToken},
};

pub(super) struct Backend {
    // Pins include every ancestor, including volume root: no FILE_SHARE_DELETE.
    // Keep them alive for the lifetime of all path-based child operations.
    pins: Vec<File>,
    root: Vec<u16>, // handle-verified volume-GUID path, no trailing NUL
    security: Security,
}

// LocalFree owns only buffers returned by Win32 security conversion/query APIs.
struct Local(*mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}
struct Security {
    // usize storage provides TOKEN_USER alignment and owns its embedded SID.
    token_user: Vec<usize>,
    // Self-relative descriptor copied into aligned Rust-owned storage. This keeps
    // Store Send + Sync without an unsafe impl or retained foreign pointers.
    descriptor: Vec<usize>,
}
fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}
fn terminated(s: &[u16]) -> Vec<u16> {
    s.iter().copied().chain(Some(0)).collect()
}
fn io_error(error: std::io::Error) -> Error {
    match error.raw_os_error().map(|e| e as u32) {
        Some(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) => Error::Missing,
        _ => Error::Storage,
    }
}
fn last_error() -> Error {
    io_error(std::io::Error::last_os_error())
}
fn remove_owned_stage(file: &File, stage: &[u16]) -> Result<(), Error> {
    // An error from rename/flush is not proof the object stayed at the stage
    // name. Never mark an already-published final object for deletion.
    if stage.last() != Some(&0) || canonical(file)? != stage[..stage.len() - 1] {
        return Err(Error::Storage);
    }
    // Also reopen the original stage entry and compare identity. A failed
    // write-through rename may already have moved the object; a stale opened
    // name must never authorize deleting its final link.
    let handle = unsafe {
        CreateFileW(
            stage.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(Error::Storage);
    }
    let entry = unsafe { File::from_raw_handle(handle) };
    if !same(&info(file, false)?, &info(&entry, false)?) {
        return Err(Error::Storage);
    }
    // SAFETY: the CREATE_NEW handle owns DELETE access; disposition is a live
    // correctly sized buffer. Deletion binds to that object, never a reused path.
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            raw(file),
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(Error::Storage);
    }
    Ok(())
}
fn raw(file: &File) -> HANDLE {
    file.as_raw_handle()
}

impl Security {
    fn new() -> Result<Self, Error> {
        // SAFETY: all API out-pointers are aligned live locals/buffers; successful
        // handles transfer exactly once to OwnedHandle and LocalFree allocations
        // to Local. No token/SID/key material is formatted into diagnostics.
        unsafe {
            let mut thread = ptr::null_mut();
            if OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut thread) != 0 {
                let _owned = OwnedHandle::from_raw_handle(thread);
                return Err(Error::Unsupported); // no impersonated storage authority
            }
            if GetLastError() != ERROR_NO_TOKEN {
                return Err(Error::Root);
            }
            let mut token = ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(Error::Root);
            }
            let token = OwnedHandle::from_raw_handle(token);
            let mut bytes = 0;
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                ptr::null_mut(),
                0,
                &mut bytes,
            );
            if bytes < size_of::<TOKEN_USER>() as u32 || bytes > 65536 {
                return Err(Error::Root);
            }
            let mut token_user = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
            if GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                token_user.as_mut_ptr().cast(),
                bytes,
                &mut bytes,
            ) == 0
            {
                return Err(Error::Root);
            }
            let sid = (*(token_user.as_ptr() as *const TOKEN_USER)).User.Sid;
            if IsValidSid(sid) == 0 {
                return Err(Error::Root);
            }
            let mut text = ptr::null_mut();
            if ConvertSidToStringSidW(sid, &mut text) == 0 {
                return Err(Error::Root);
            }
            let allocation = Local(text.cast());
            let mut n = 0;
            while n < 256 && *text.add(n) != 0 {
                n += 1;
            }
            if n == 256 {
                return Err(Error::Root);
            }
            let sid_text =
                String::from_utf16(std::slice::from_raw_parts(text, n)).map_err(|_| Error::Root)?;
            drop(allocation);
            // Explicit owner, protected DACL, current user only. No inheritance.
            let sddl = wide(OsStr::new(&format!("O:{sid_text}D:P(A;;FA;;;{sid_text})")));
            let mut descriptor = ptr::null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                ptr::null_mut(),
            ) == 0
            {
                return Err(Error::Root);
            }
            let allocation = Local(descriptor);
            let mut control = 0;
            let mut revision = 0;
            if GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) == 0
                || control & SE_SELF_RELATIVE == 0
            {
                return Err(Error::Root);
            }
            let len = GetSecurityDescriptorLength(descriptor) as usize;
            if len == 0 || len > 65536 {
                return Err(Error::Root);
            }
            let mut owned = vec![0usize; len.div_ceil(size_of::<usize>())];
            ptr::copy_nonoverlapping(
                descriptor.cast::<u8>(),
                owned.as_mut_ptr().cast::<u8>(),
                len,
            );
            if IsValidSecurityDescriptor(owned.as_ptr() as *mut c_void) == 0 {
                return Err(Error::Root);
            }
            drop(allocation);
            Ok(Self {
                token_user,
                descriptor: owned,
            })
        }
    }
    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.descriptor.as_ptr() as *mut c_void,
            bInheritHandle: 0,
        }
    }
    fn sid(&self) -> PSID {
        // SAFETY: initialized TOKEN_USER buffer is aligned and remains owned by self.
        unsafe { (*(self.token_user.as_ptr() as *const TOKEN_USER)).User.Sid }
    }
    fn validate(&self, file: &File) -> Result<(), Error> {
        // SAFETY: GetSecurityInfo returns one self-contained LocalFree allocation;
        // owner/ACL/ACE pointers are borrowed only until its guard is dropped.
        unsafe {
            let mut owner = ptr::null_mut();
            let mut acl = ptr::null_mut();
            let mut descriptor = ptr::null_mut();
            let status = GetSecurityInfo(
                raw(file),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                ptr::null_mut(),
                &mut acl,
                ptr::null_mut(),
                &mut descriptor,
            );
            let _allocation = Local(descriptor);
            if status != 0
                || descriptor.is_null()
                || owner.is_null()
                || acl.is_null()
                || IsValidSid(owner) == 0
                || EqualSid(owner, self.sid()) == 0
                || IsValidAcl(acl) == 0
            {
                return Err(Error::Root);
            }
            let mut control = 0;
            let mut revision = 0;
            if GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) == 0
                || control & SE_DACL_PROTECTED == 0
            {
                return Err(Error::Root);
            }
            // Deliberately narrow: reject denies, object/callback/conditional ACEs,
            // inherited/inherit-only entries, and every unknown allow SID.
            // Existing SYSTEM/Administrators grants are trusted OS admin authority.
            for i in 0..(*acl).AceCount as u32 {
                let mut entry = ptr::null_mut();
                if GetAce(acl, i, &mut entry) == 0 || entry.is_null() {
                    return Err(Error::Root);
                }
                let header = &*(entry as *const ACE_HEADER);
                if header.AceType != 0 || header.AceFlags != 0 || header.AceSize < 16 {
                    return Err(Error::Root);
                }
                // SID begins at offset 8; prove its variable length is inside ACE
                // before allowing any SID API to consume it.
                let sid = (entry as *mut u8).add(8);
                let count = *sid.add(1) as usize;
                if count > 15 || 8 + 8 + 4 * count > header.AceSize as usize {
                    return Err(Error::Root);
                }
                let sid = sid.cast();
                if IsValidSid(sid) == 0 {
                    return Err(Error::Root);
                }
                if EqualSid(sid, self.sid()) == 0
                    && IsWellKnownSid(sid, WinLocalSystemSid) == 0
                    && IsWellKnownSid(sid, WinBuiltinAdministratorsSid) == 0
                {
                    return Err(Error::Root);
                }
            }
            Ok(())
        }
    }
}

fn info(file: &File, directory: bool) -> Result<BY_HANDLE_FILE_INFORMATION, Error> {
    // SAFETY: valid owned handle and correctly sized initialized out-buffer.
    unsafe {
        let mut value = zeroed::<BY_HANDLE_FILE_INFORMATION>();
        if GetFileType(raw(file)) != FILE_TYPE_DISK
            || GetFileInformationByHandle(raw(file), &mut value) == 0
        {
            return Err(Error::Unsupported);
        }
        if value.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE) != 0
            || (value.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) != directory
        {
            return Err(Error::Root);
        }
        if value.nFileIndexHigh == 0 && value.nFileIndexLow == 0 {
            return Err(Error::Unsupported);
        }
        if !directory && value.nNumberOfLinks != 1 {
            return Err(Error::Root);
        }
        Ok(value)
    }
}
fn same(a: &BY_HANDLE_FILE_INFORMATION, b: &BY_HANDLE_FILE_INFORMATION) -> bool {
    a.dwVolumeSerialNumber == b.dwVolumeSerialNumber
        && a.nFileIndexHigh == b.nFileIndexHigh
        && a.nFileIndexLow == b.nFileIndexLow
}
fn canonical(file: &File) -> Result<Vec<u16>, Error> {
    // SAFETY: output is bounded and API length checked; no uninitialized reads.
    let mut value = vec![0u16; 32768];
    let n = unsafe {
        GetFinalPathNameByHandleW(
            raw(file),
            value.as_mut_ptr(),
            value.len() as u32,
            VOLUME_NAME_GUID,
        )
    } as usize;
    if n == 0 || n >= value.len() {
        return Err(Error::Unsupported);
    }
    value.truncate(n);
    let text = String::from_utf16(&value).map_err(|_| Error::Unsupported)?;
    if !text.starts_with("\\\\?\\Volume{") {
        return Err(Error::Unsupported);
    }
    Ok(value)
}
fn open_dir(path: &[u16]) -> Result<File, Error> {
    let path = terminated(path);
    // SAFETY: path is NUL-terminated; raw handle transferred exactly once.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            FILE_READ_ATTRIBUTES | READ_CONTROL,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(last_error());
    }
    let file = unsafe { File::from_raw_handle(handle) };
    info(&file, true)?;
    Ok(file)
}
fn local_ntfs(file: &File, volume: &[u16]) -> Result<(), Error> {
    let volume = terminated(volume);
    let mut flags = 0;
    let mut fs = [0u16; 32];
    // SAFETY: handle and output buffers are valid; nullable unused fields per API.
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            raw(file),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut flags,
            fs.as_mut_ptr(),
            fs.len() as u32,
        )
    };
    // FILE_PERSISTENT_ACLS = 0x8, DRIVE_FIXED = 3. Reject remote/removable and
    // every filesystem not explicitly covered by this NTFS v1 contract.
    if ok == 0
        || flags & 8 == 0
        || unsafe { GetDriveTypeW(volume.as_ptr()) } != 3
        || fs[..5] != [78, 84, 70, 83, 0]
    {
        return Err(Error::Unsupported);
    }
    Ok(())
}

impl Backend {
    fn new(root: &Path) -> Result<Self, Error> {
        let units: Vec<u16> = root.as_os_str().encode_wide().collect();
        // Only native DOS absolute C:\component\root spellings. Reject UNC,
        // devices, ADS, Win32 trimming, aliases, traversal and ambiguous Unicode.
        let text = String::from_utf16(&units).map_err(|_| Error::Unsupported)?;
        let b = text.as_bytes();
        if b.len() < 6 || !b[0].is_ascii_alphabetic() || &b[1..3] != b":\\" {
            return Err(Error::Unsupported);
        }
        let parts: Vec<&str> = text[3..].split('\\').collect();
        if parts.len() < 2
            || parts.iter().any(|s| {
                s.is_empty()
                    || s.ends_with([' ', '.'])
                    || s.chars().any(|c| c < ' ' || "<>:\"/|?*".contains(c))
            })
        {
            return Err(Error::Root);
        }
        let security = Security::new()?;
        let mut pins = Vec::new();
        let volume_path: Vec<u16> = text[..3].encode_utf16().collect();
        let volume = open_dir(&volume_path).map_err(|_| Error::Root)?;
        let volume_guid = canonical(&volume)?;
        local_ntfs(&volume, &volume_guid)?;
        pins.push(volume);
        let mut path = volume_guid.clone();
        // Every traversed directory is opened no-reparse and pinned before the
        // next component. Trusted native ancestors must not change ACL/reparse
        // attributes during construction/use (same-user/admin compromise excluded).
        for (i, component) in parts.iter().enumerate() {
            if path.last() != Some(&(b'\\' as u16)) {
                path.push(b'\\' as u16);
            }
            path.extend(component.encode_utf16());
            let final_component = i + 1 == parts.len();
            if final_component {
                security.validate(pins.last().ok_or(Error::Root)?)?;
                let name = terminated(&path);
                let sa = security.attributes();
                let created = unsafe { CreateDirectoryW(name.as_ptr(), &sa) };
                if created == 0 && unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
                    return Err(Error::Root);
                }
            }
            let directory = open_dir(&path).map_err(|_| Error::Root)?;
            let expected = info(&directory, true)?;
            if expected.dwVolumeSerialNumber != info(&pins[0], true)?.dwVolumeSerialNumber {
                return Err(Error::Unsupported);
            }
            let actual_path = canonical(&directory)?;
            // No short-name / normalization / mount alias acceptance. Open the
            // canonical spelling and compare object identity before caching it.
            if String::from_utf16(&actual_path)
                .map_err(|_| Error::Root)?
                .to_lowercase()
                != String::from_utf16(&path)
                    .map_err(|_| Error::Root)?
                    .to_lowercase()
            {
                return Err(Error::Root);
            }
            let check = open_dir(&actual_path).map_err(|_| Error::Root)?;
            if !same(&expected, &info(&check, true)?) {
                return Err(Error::Root);
            }
            if final_component {
                security.validate(&directory)?;
            }
            pins.push(directory);
            path = actual_path;
        }
        Ok(Self {
            pins,
            root: path,
            security,
        })
    }
    fn check_pins(&self) -> Result<(), Error> {
        for pin in &self.pins {
            info(pin, true)?;
        }
        self.security.validate(&self.pins[self.pins.len() - 2])?;
        self.security.validate(self.pins.last().ok_or(Error::Root)?)
    }
    fn child(&self, name: &str) -> Vec<u16> {
        self.root
            .iter()
            .copied()
            .chain(Some(b'\\' as u16))
            .chain(name.encode_utf16())
            .chain(Some(0))
            .collect()
    }
    fn read_ciphertext(&self, ctx: &Context<'_>, descriptor: &Artifact) -> Result<Vec<u8>, Error> {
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
        self.check_pins()?;
        let name = self.child(&descriptor.sha256);
        // Exclude write/delete sharing for the lifetime of both hash passes.
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | READ_CONTROL,
                FILE_SHARE_READ,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT,
                ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        let mut file = unsafe { File::from_raw_handle(handle) };
        let metadata = info(&file, false)?;
        self.security.validate(&file)?;
        if ((metadata.nFileSizeHigh as u64) << 32 | metadata.nFileSizeLow as u64)
            != descriptor.bytes
        {
            return Err(Error::Descriptor);
        }
        let mut digest = Sha256::new();
        let mut buffer = [0u8; 65536];
        let mut remaining = descriptor.bytes;
        while remaining != 0 {
            let take = remaining.min(buffer.len() as u64) as usize;
            file.read_exact(&mut buffer[..take]).map_err(io_error)?;
            digest.update(&buffer[..take]);
            remaining -= take as u64;
        }
        let mut extra = [0];
        if file.read(&mut extra).map_err(io_error)? != 0
            || hex::encode(digest.finalize()) != descriptor.sha256
        {
            return Err(Error::Descriptor);
        }
        file.seek(SeekFrom::Start(0)).map_err(io_error)?;
        let mut encrypted = vec![0; total];
        file.read_exact(&mut encrypted).map_err(io_error)?;
        if file.read(&mut extra).map_err(io_error)? != 0
            || hex::encode(Sha256::digest(&encrypted)) != descriptor.sha256
        {
            return Err(Error::Descriptor);
        }
        Ok(encrypted)
    }
}

impl Store {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, Error> {
        Ok(Self {
            windows: Backend::new(root.as_ref())?,
        })
    }
    pub fn publish(
        &self,
        key: &Zeroizing<[u8; 32]>,
        ctx: &Context<'_>,
        plaintext: &[u8],
    ) -> Result<Artifact, Error> {
        checked_envelope_len(
            ctx,
            u64::try_from(plaintext.len()).map_err(|_| Error::Size)?,
        )?;
        let encrypted = artifact::seal(key, ctx, plaintext).map_err(Error::Codec)?;
        self.publish_encrypted(ctx, &encrypted)
    }
    // Private seam accepts only already sealed bytes from publish; permits exact
    // duplicate/collision regression tests without controlling AEAD randomness.
    fn publish_encrypted(&self, ctx: &Context<'_>, encrypted: &[u8]) -> Result<Artifact, Error> {
        let descriptor = Artifact {
            sha256: hex::encode(Sha256::digest(encrypted)),
            bytes: encrypted.len() as u64,
        };
        self.windows.check_pins()?;
        let stage = self
            .windows
            .child(&format!(".stage-{}", uuid::Uuid::new_v4()));
        let sa = self.windows.security.attributes();
        // CREATE_NEW is exclusive; a collided name is never owned or removed.
        let handle = unsafe {
            CreateFileW(
                stage.as_ptr(),
                GENERIC_READ | GENERIC_WRITE | READ_CONTROL | DELETE,
                FILE_SHARE_READ | FILE_SHARE_DELETE,
                &sa,
                CREATE_NEW,
                FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_WRITE_THROUGH,
                ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        let mut file = unsafe { File::from_raw_handle(handle) };
        let written = (|| {
            info(&file, false)?;
            self.windows.security.validate(&file)?;
            file.write_all(encrypted).map_err(io_error)?;
            file.sync_all().map_err(io_error)
        })();
        // The stage (unlike the ancestor pins) shares DELETE so MoveFileEx can
        // rename it while this handle stays live. Failed publication deletes
        // exactly our CREATE_NEW-owned object through that handle, never a path.
        if let Err(error) = written {
            remove_owned_stage(&file, &stage)?;
            return Err(error);
        }
        if let Err(error) = self.windows.check_pins() {
            remove_owned_stage(&file, &stage)?;
            return Err(error);
        }
        let destination = self.windows.child(&descriptor.sha256);
        // No REPLACE_EXISTING, COPY_ALLOWED, DELAY_UNTIL_REBOOT, or fallback.
        let moved =
            unsafe { MoveFileExW(stage.as_ptr(), destination.as_ptr(), MOVEFILE_WRITE_THROUGH) };
        if moved == 0 {
            let error = unsafe { GetLastError() };
            remove_owned_stage(&file, &stage)?;
            if error != ERROR_ALREADY_EXISTS && error != ERROR_FILE_EXISTS {
                return Err(Error::Storage);
            }
        }
        // Release our writer before the final no-write-sharing verified read.
        drop(file);
        self.windows.read_ciphertext(ctx, &descriptor)?;
        Ok(descriptor)
    }
    /// Ciphertext integrity only, not AEAD/context authority.
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Retained for Windows storage harness")
    )]
    pub fn verify(&self, ctx: &Context<'_>, descriptor: &Artifact) -> Result<(), Error> {
        self.windows.read_ciphertext(ctx, descriptor).map(|_| ())
    }
    pub fn open(
        &self,
        key: &Zeroizing<[u8; 32]>,
        ctx: &Context<'_>,
        descriptor: &Artifact,
    ) -> Result<Zeroizing<Vec<u8>>, Error> {
        let encrypted = self.windows.read_ciphertext(ctx, descriptor)?;
        artifact::open(key, ctx, &encrypted).map_err(Error::Codec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_is_verified_and_conflicting_entry_is_never_replaced() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<Store>();
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("private");
        let security = Security::new().unwrap();
        let sa = security.attributes();
        assert_ne!(
            unsafe { CreateDirectoryW(wide(parent.as_os_str()).as_ptr(), &sa) },
            0
        );
        let root = parent.join("blobs");
        let store = Store::new(&root).unwrap();
        let key = Zeroizing::new([6; 32]);
        let ctx = Context::new("p", "snapshot", "s", "a", "source_text", 1).unwrap();
        let encrypted = artifact::seal(&key, &ctx, b"synthetic immutable data").unwrap();
        let descriptor = store.publish_encrypted(&ctx, &encrypted).unwrap();
        let duplicate = store.publish_encrypted(&ctx, &encrypted).unwrap();
        assert_eq!(descriptor.sha256, duplicate.sha256);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        let path = root.join(&descriptor.sha256);
        let final_handle = unsafe {
            CreateFileW(
                wide(path.as_os_str()).as_ptr(),
                FILE_READ_ATTRIBUTES | DELETE,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT,
                ptr::null_mut(),
            )
        };
        assert_ne!(final_handle, INVALID_HANDLE_VALUE);
        let final_file = unsafe { File::from_raw_handle(final_handle) };
        let not_this_name = store.windows.child(".stage-not-this-final-object");
        assert!(remove_owned_stage(&final_file, &not_this_name).is_err());
        drop(final_file);
        assert_eq!(std::fs::read(&path).unwrap(), encrypted);
        std::fs::write(&path, b"conflicting synthetic entry").unwrap();
        assert!(store.publish_encrypted(&ctx, &encrypted).is_err());
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"conflicting synthetic entry"
        );
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
    }
}
