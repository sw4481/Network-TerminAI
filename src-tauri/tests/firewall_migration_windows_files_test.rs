//! Windows runtime tests, also checked offline without linking on non-Windows hosts.
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
#[expect(
    dead_code,
    reason = "Offline Windows harness borrows VaultLock without session consumers"
)]
#[path = "../src/vault/lock.rs"]
pub mod existing_lock;
pub mod vault {
    pub use crate::{existing_aead as aead, existing_lock::VaultLock};
}
#[path = "../src/courses/artifacts.rs"]
pub mod course_artifacts;
pub mod courses {
    pub use crate::course_artifacts as artifacts;
}
#[expect(
    dead_code,
    reason = "Offline Windows fixture borrows migration modules without production callers"
)]
#[path = "../src/firewall_migration/mod.rs"]
pub mod firewall_migration;

#[cfg(all(test, windows))]
mod tests {
    use super::courses::artifacts::{Artifact, MAX_ARTIFACT_BYTES};
    use super::firewall_migration::{
        artifact::Context,
        files::{Error, Store},
    };
    use std::{fs, os::windows::ffi::OsStrExt, ptr};
    use windows_sys::Win32::{
        Foundation::*,
        Security::{Authorization::*, *},
        Storage::FileSystem::*,
        System::Threading::*,
    };
    use zeroize::Zeroizing;

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(Some(0)).collect()
    }
    fn context(format: &str) -> Context<'_> {
        Context::new("p", "snapshot", "s", "a", format, 1).unwrap()
    }
    // Synthetic fixtures only; no shell, credentials, inherited public ACL, or production data.
    fn private_dir(path: &std::path::Path, public: bool) {
        unsafe {
            let mut token = ptr::null_mut();
            assert_ne!(
                OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token),
                0
            );
            let mut bytes = 0;
            GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut bytes);
            let mut info = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
            assert_ne!(
                GetTokenInformation(
                    token,
                    TokenUser,
                    info.as_mut_ptr().cast(),
                    bytes,
                    &mut bytes
                ),
                0
            );
            let sid = (*(info.as_ptr() as *const TOKEN_USER)).User.Sid;
            let mut text = ptr::null_mut();
            assert_ne!(ConvertSidToStringSidW(sid, &mut text), 0);
            let mut n = 0;
            while *text.add(n) != 0 {
                n += 1;
            }
            let sid = String::from_utf16(std::slice::from_raw_parts(text, n)).unwrap();
            LocalFree(text.cast());
            CloseHandle(token);
            let extra = if public {
                "(A;;FR;;;WD)"
            } else {
                "(A;;FA;;;SY)(A;;FA;;;BA)"
            };
            let sddl = wide(std::ffi::OsStr::new(&format!(
                "O:{sid}D:P(A;;FA;;;{sid}){extra}"
            )));
            let mut sd = ptr::null_mut();
            assert_ne!(
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    1,
                    &mut sd,
                    ptr::null_mut()
                ),
                0
            );
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let result = CreateDirectoryW(wide(path.as_os_str()).as_ptr(), &sa);
            LocalFree(sd);
            assert_ne!(result, 0);
        }
    }
    fn setup() -> (tempfile::TempDir, std::path::PathBuf, Store) {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("private");
        private_dir(&parent, false);
        let root = parent.join("blobs");
        let store = Store::new(&root).unwrap();
        (temp, root, store)
    }
    #[test]
    fn encrypted_roundtrip_context_descriptor_missing_size_and_ciphertext_only() {
        let (_temp, root, store) = setup();
        let key = Zeroizing::new([9; 32]);
        let ctx = context("source_text");
        let plain = b"synthetic Windows configuration";
        let descriptor = store.publish(&key, &ctx, plain).unwrap();
        assert_eq!(
            &**store.open(&key, &ctx, &descriptor).as_ref().unwrap(),
            plain
        );
        let disk = fs::read(root.join(&descriptor.sha256)).unwrap();
        assert!(!disk.windows(plain.len()).any(|w| w == plain));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        assert!(store
            .open(&Zeroizing::new([8; 32]), &ctx, &descriptor)
            .is_err());
        assert!(store
            .open(&key, &context("source_inventory"), &descriptor)
            .is_err());
        assert!(store.verify(&ctx, &descriptor).is_ok());
        let missing = Artifact {
            sha256: "0".repeat(64),
            bytes: descriptor.bytes,
        };
        assert!(matches!(store.verify(&ctx, &missing), Err(Error::Missing)));
        let oversized = Artifact {
            sha256: descriptor.sha256.clone(),
            bytes: MAX_ARTIFACT_BYTES + 1,
        };
        assert!(matches!(store.verify(&ctx, &oversized), Err(Error::Size)));
        let traversal = Artifact {
            sha256: "../bad".into(),
            bytes: descriptor.bytes,
        };
        assert!(matches!(
            store.verify(&ctx, &traversal),
            Err(Error::Descriptor)
        ));
        assert!(store
            .verify(&context("source_inventory"), &descriptor)
            .is_ok());
        let mut corrupt = disk;
        *corrupt.last_mut().unwrap() ^= 1;
        fs::write(root.join(&descriptor.sha256), &corrupt).unwrap();
        assert!(matches!(
            store.verify(&ctx, &descriptor),
            Err(Error::Descriptor)
        ));
        fs::write(root.join(&descriptor.sha256), b"corrupt").unwrap();
        assert!(store.verify(&ctx, &descriptor).is_err());
        let empty = store.publish(&key, &ctx, b"").unwrap();
        assert!(store.open(&key, &ctx, &empty).unwrap().is_empty());
    }
    #[test]
    fn private_acl_missing_parent_and_pinned_root() {
        let (temp, root, store) = setup();
        assert!(fs::rename(&root, root.with_file_name("moved")).is_err());
        assert!(fs::rename(root.parent().unwrap(), temp.path().join("moved-parent")).is_err());
        let public = temp.path().join("public");
        private_dir(&public, true);
        assert!(matches!(Store::new(public.join("blobs")), Err(Error::Root)));
        assert!(!public.join("blobs").exists());
        let public_root = root.with_file_name("public-root");
        private_dir(&public_root, true);
        assert!(matches!(Store::new(&public_root), Err(Error::Root)));
        assert!(public_root.is_dir()); // never repaired or removed
        assert!(Store::new(temp.path().join("absent").join("blobs")).is_err());
        for unsupported in [
            "unused",
            r"\\server\share\blobs",
            r"\\?\C:\private\blobs",
            "C:relative",
        ] {
            assert!(matches!(Store::new(unsupported), Err(Error::Unsupported)));
        }
        let key = Zeroizing::new([7; 32]);
        let ctx = context("source_text");
        let d = store.publish(&key, &ctx, b"still pinned").unwrap();
        assert!(store.verify(&ctx, &d).is_ok());
    }
    #[test]
    fn reparse_root_and_final_entry_are_rejected() {
        let (temp, root, store) = setup();
        // Requires Developer Mode or symlink privilege; failure is NOT silently skipped.
        let alias = root.with_file_name("alias");
        std::os::windows::fs::symlink_dir(&root, &alias)
            .expect("Windows symlink test prerequisite");
        assert!(Store::new(&alias).is_err());
        let ctx = context("source_text");
        let key = Zeroizing::new([4; 32]);
        let d = store.publish(&key, &ctx, b"synthetic").unwrap();
        let outside = temp.path().join("outside");
        fs::rename(root.join(&d.sha256), &outside).unwrap();
        std::os::windows::fs::symlink_file(&outside, root.join(&d.sha256))
            .expect("Windows symlink test prerequisite");
        assert!(store.verify(&ctx, &d).is_err());
        fs::remove_file(root.join(&d.sha256)).unwrap();
        fs::create_dir(root.join(&d.sha256)).unwrap();
        assert!(store.verify(&ctx, &d).is_err());
        fs::remove_dir(root.join(&d.sha256)).unwrap();
        fs::hard_link(&outside, root.join(&d.sha256)).unwrap();
        assert!(store.verify(&ctx, &d).is_err());
    }
}
