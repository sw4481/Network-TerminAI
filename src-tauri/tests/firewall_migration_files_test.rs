//! Also an isolated offline library target; all implementation shims are real source files.
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
#[expect(
    dead_code,
    reason = "Isolated files harness borrows VaultLock without session consumers"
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
    reason = "Isolated files harness borrows migration modules without production callers"
)]
#[path = "../src/firewall_migration/mod.rs"]
pub mod firewall_migration;

#[cfg(all(test, unix))]
mod tests {
    use super::courses::artifacts::{Artifact, ArtifactStore, MAX_ARTIFACT_BYTES};
    use super::firewall_migration::{artifact, files::*};
    use sha2::{Digest, Sha256};
    use std::fs;
    use std::io::Write;
    use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
    use tempfile::TempDir;
    use zeroize::Zeroizing;

    fn context(format: &str) -> artifact::Context<'_> {
        artifact::Context::new("p", "snapshot", "s", "a", format, 1).unwrap()
    }
    fn private_temp() -> TempDir {
        tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap()
    }
    fn setup() -> (TempDir, Store) {
        let temp = private_temp();
        let store = Store::new(temp.path().join("migration-only")).unwrap();
        (temp, store)
    }
    fn forged(root: &std::path::Path, bytes: &[u8]) -> Artifact {
        let descriptor = Artifact {
            sha256: hex::encode(Sha256::digest(bytes)),
            bytes: bytes.len() as u64,
        };
        fs::write(root.join(&descriptor.sha256), bytes).unwrap();
        descriptor
    }

    #[test]
    fn private_parent_required_and_root_symlink_suffixes_cannot_bypass_checks() {
        let temp = private_temp();
        let public = temp.path().join("public-parent");
        fs::create_dir(&public).unwrap();
        fs::set_permissions(&public, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            Store::new(public.join("no-create")),
            Err(Error::Root)
        ));
        assert!(!public.join("no-create").exists());
        let link = temp.path().join("alias");
        symlink(&public, &link).unwrap();
        for suffix in ["/", "/.", "/../new-root"] {
            assert!(matches!(
                Store::new(format!("{}{suffix}", link.display())),
                Err(Error::Root)
            ));
        }
        assert_eq!(fs::metadata(&public).unwrap().mode() & 0o777, 0o755);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn darwin_extended_acl_cannot_override_private_mode_bits() {
        let temp = private_temp();
        let root = temp.path().join("acl-root");
        fs::DirBuilder::new().create(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        let result = std::process::Command::new("/bin/chmod")
            .args(["+a", "everyone allow read,search"])
            .arg(&root)
            .output()
            .unwrap();
        assert!(result.status.success());
        assert_eq!(fs::metadata(&root).unwrap().mode() & 0o777, 0o700);
        assert!(matches!(Store::new(&root), Err(Error::Root)));
        assert_eq!(fs::metadata(&root).unwrap().mode() & 0o777, 0o700);
    }

    #[test]
    fn encrypted_roundtrip_private_root_and_only_ciphertext_published() {
        let (temp, store) = setup();
        let root = temp.path().join("migration-only");
        let key = Zeroizing::new([9; 32]);
        let plain = b"private synthetic configuration not for logs";
        for plaintext in [b"".as_slice(), plain] {
            let a = store
                .publish(&key, &context("source_text"), plaintext)
                .unwrap();
            assert_eq!(a.bytes, plaintext.len() as u64 + 44);
            store.verify(&context("source_text"), &a).unwrap();
            assert_eq!(
                store
                    .open(&key, &context("source_text"), &a)
                    .unwrap()
                    .as_slice(),
                plaintext
            );
            let encrypted = fs::read(root.join(&a.sha256)).unwrap();
            assert_eq!(&encrypted[..8], b"TFWMIG01");
            assert!(!encrypted.windows(plain.len()).any(|w| w == plain));
            assert_eq!(
                fs::metadata(root.join(&a.sha256)).unwrap().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(fs::metadata(&root).unwrap().mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(&root).unwrap().uid(), unsafe {
            libc::geteuid()
        });
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        for entry in fs::read_dir(root).unwrap() {
            let name = entry.unwrap().file_name();
            assert_eq!(name.to_str().unwrap().len(), 64); // no plaintext/temp leftovers
        }
    }

    #[test]
    fn wrong_key_context_corruption_missing_and_descriptor_fail_closed() {
        let (temp, store) = setup();
        let key = Zeroizing::new([9; 32]);
        let ctx = context("source_text");
        let a = store.publish(&key, &ctx, b"private synthetic").unwrap();
        assert_eq!(
            store.open(&Zeroizing::new([8; 32]), &ctx, &a).unwrap_err(),
            Error::Codec(artifact::Error::Authentication)
        );
        let other = artifact::Context::new("q", "snapshot", "s", "a", "source_text", 1).unwrap();
        assert_eq!(
            store.open(&key, &other, &a).unwrap_err(),
            Error::Codec(artifact::Error::Authentication)
        );
        for sha256 in ["../outside".to_owned(), "A".repeat(64), "0".repeat(63)] {
            let bad = Artifact {
                sha256,
                bytes: a.bytes,
            };
            assert_eq!(store.open(&key, &ctx, &bad).unwrap_err(), Error::Descriptor);
        }
        let bad_length = Artifact {
            sha256: a.sha256.clone(),
            bytes: a.bytes + 1,
        };
        assert!(store.open(&key, &ctx, &bad_length).is_err());
        let path = temp.path().join("migration-only").join(&a.sha256);
        let mut damaged = fs::read(&path).unwrap();
        damaged[28] ^= 1;
        fs::write(&path, &damaged).unwrap();
        assert!(store.verify(&ctx, &a).is_err());
        assert!(store.open(&key, &ctx, &a).is_err());
        fs::remove_file(&path).unwrap();
        assert_eq!(store.open(&key, &ctx, &a).unwrap_err(), Error::Missing);
    }

    #[test]
    fn valid_cipher_hash_does_not_bypass_magic_length_or_authentication() {
        let (temp, store) = setup();
        let root = temp.path().join("migration-only");
        let key = Zeroizing::new([9; 32]);
        let ctx = context("source_text");
        let original = artifact::seal(&key, &ctx, b"private synthetic").unwrap();
        for (offset, expected) in [
            (0, artifact::Error::Magic),
            (8, artifact::Error::Length),
            (16, artifact::Error::Authentication),
            (28, artifact::Error::Authentication),
        ] {
            let mut damaged = original.clone();
            damaged[offset] ^= 1;
            let a = forged(&root, &damaged);
            assert_eq!(
                store.open(&key, &ctx, &a).unwrap_err(),
                Error::Codec(expected)
            );
        }
    }

    #[test]
    fn root_and_blob_symlinks_and_nonprivate_roots_are_rejected_without_chmod() {
        let temp = private_temp();
        let public = temp.path().join("public");
        fs::create_dir(&public).unwrap();
        fs::set_permissions(&public, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(Store::new(&public), Err(Error::Root)));
        assert_eq!(fs::metadata(&public).unwrap().mode() & 0o777, 0o755);
        let link = temp.path().join("link");
        symlink(&public, &link).unwrap();
        assert!(matches!(Store::new(&link), Err(Error::Root)));
        let plain_file = temp.path().join("not-directory");
        fs::write(&plain_file, b"unchanged").unwrap();
        assert!(matches!(Store::new(&plain_file), Err(Error::Root)));
        assert!(!temp.path().join("missing").exists());
        assert!(Store::new(temp.path().join("missing/child")).is_err());
        assert!(!temp.path().join("missing").exists());
        let (_owned, store) = setup();
        let a = Artifact {
            sha256: "0".repeat(64),
            bytes: 44,
        };
        // A separate store lets the test place the exact malicious on-disk entry.
        let (owned, attacked) = setup();
        symlink(
            &plain_file,
            owned.path().join("migration-only").join(&a.sha256),
        )
        .unwrap();
        assert!(attacked
            .open(&Zeroizing::new([9; 32]), &context("source_text"), &a)
            .is_err());
        assert!(store.verify(&context("source_text"), &a).is_err());
        assert_eq!(fs::read(plain_file).unwrap(), b"unchanged");
    }

    #[test]
    fn root_descriptor_stays_anchored_after_path_replacement() {
        let (temp, store) = setup();
        let original = temp.path().join("migration-only");
        let moved = temp.path().join("moved");
        let outside = temp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::rename(&original, &moved).unwrap();
        symlink(&outside, &original).unwrap();
        let key = Zeroizing::new([9; 32]);
        let a = store
            .publish(&key, &context("source_text"), b"synthetic")
            .unwrap();
        assert!(moved.join(&a.sha256).is_file());
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
        assert_eq!(
            store
                .open(&key, &context("source_text"), &a)
                .unwrap()
                .as_slice(),
            b"synthetic"
        );
    }

    #[test]
    fn actual_reused_store_never_overwrites_existing_hash_entry() {
        let temp = private_temp();
        let blobs = ArtifactStore::new(temp.path().join("migration-only")).unwrap();
        let encrypted = artifact::seal(
            &Zeroizing::new([9; 32]),
            &context("source_text"),
            b"synthetic",
        )
        .unwrap();
        let hash = hex::encode(Sha256::digest(&encrypted));
        let publish = || {
            let mut source = tempfile::tempfile_in(temp.path()).unwrap();
            source.write_all(&encrypted).unwrap();
            blobs.publish(source, encrypted.len() as u64, &hash)
        };
        let a = publish().unwrap();
        assert_eq!(publish().unwrap(), a);
        let path = temp.path().join("migration-only").join(&hash);
        fs::write(&path, b"existing must not be overwritten").unwrap();
        assert!(publish().is_err());
        assert_eq!(fs::read(path).unwrap(), b"existing must not be overwritten");
    }

    #[test]
    fn role_and_blob_caps_before_allocation_and_errors_are_owned() {
        let source = context("source_text");
        assert_eq!(
            checked_envelope_len(&source, MAX_ARTIFACT_BYTES - 44).unwrap(),
            MAX_ARTIFACT_BYTES as usize
        );
        assert_eq!(
            checked_envelope_len(&source, MAX_ARTIFACT_BYTES - 43),
            Err(Error::Size)
        );
        for (format, cap) in [("conversion_revision", 128 * 1024 * 1024), ("scope", 65536)] {
            let ctx = context(format);
            assert_eq!(checked_envelope_len(&ctx, cap).unwrap(), cap as usize + 44);
            assert_eq!(checked_envelope_len(&ctx, cap + 1), Err(Error::Size));
        }
        assert_eq!(checked_envelope_len(&source, u64::MAX), Err(Error::Size));
        let (temp, store) = setup();
        for bytes in [0, 43, MAX_ARTIFACT_BYTES + 1, u64::MAX] {
            assert!(store
                .open(
                    &Zeroizing::new([9; 32]),
                    &source,
                    &Artifact {
                        sha256: "0".repeat(64),
                        bytes
                    }
                )
                .is_err());
        }
        let oversized = vec![0; 65537];
        assert_eq!(
            store
                .publish(&Zeroizing::new([9; 32]), &context("scope"), &oversized)
                .unwrap_err(),
            Error::Size
        );
        assert_eq!(
            fs::read_dir(temp.path().join("migration-only"))
                .unwrap()
                .count(),
            0
        );
        for err in [
            Error::Root,
            Error::Unsupported,
            Error::Size,
            Error::Descriptor,
            Error::Missing,
            Error::Storage,
            Error::Codec(artifact::Error::Authentication),
        ] {
            assert!(err.to_string().starts_with("FW_"));
            assert_eq!(format!("{err:?}"), err.to_string());
        }
    }
}

#[cfg(all(test, not(unix)))]
#[test]
fn unsupported_platform_fails_closed() {
    assert!(matches!(
        firewall_migration::files::Store::new("unused"),
        Err(firewall_migration::files::Error::Unsupported)
    ));
}
