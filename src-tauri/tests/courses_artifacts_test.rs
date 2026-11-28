#![cfg(unix)]

#[path = "../src/courses/artifacts.rs"]
mod artifacts;

use artifacts::{Artifact, ArtifactStore, MAX_ARTIFACT_BYTES};
use std::fs::File;
use std::io::{Read, Write};

const HELLO_HASH: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

fn hello_file() -> File {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(b"hello").unwrap();
    // Leave the cursor at EOF: publication must read the complete file.
    file
}

#[test]
fn non_regular_source_returns_before_socket_peer_closes() {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc;
    use std::time::Duration;
    let root = tempfile::tempdir().unwrap();
    let store = ArtifactStore::new(root.path()).unwrap();
    let (socket, peer) = UnixStream::pair().unwrap();
    let source = File::from(OwnedFd::from(socket));
    let (send, receive) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        send.send(store.publish(
            source,
            0,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ))
        .unwrap();
    });
    let result = receive.recv_timeout(Duration::from_secs(2));
    drop(peer);
    thread.join().unwrap();
    assert!(result.is_ok(), "Non-regular source waited for EOF");
    assert!(result.unwrap().is_err());
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
}

#[test]
fn recovery_and_replay_reject_missing_or_corrupt_assets() {
    let root = tempfile::tempdir().unwrap();
    let store = ArtifactStore::new(root.path()).unwrap();
    let artifact = Artifact {
        sha256: HELLO_HASH.into(),
        bytes: 5,
    };
    assert!(store.verify(&artifact).is_err());
    store.publish(hello_file(), 5, HELLO_HASH).unwrap();
    std::fs::write(root.path().join(HELLO_HASH), b"wrong").unwrap();
    let reopened = ArtifactStore::new(root.path()).unwrap();
    assert!(reopened.verify(&artifact).is_err());
    assert!(reopened.open(&artifact).is_err());
    assert!(reopened.publish(hello_file(), 5, HELLO_HASH).is_err());
    assert_eq!(
        std::fs::read(root.path().join(HELLO_HASH)).unwrap(),
        b"wrong"
    );
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn invalid_streams_and_metadata_never_publish_and_clean_staging() {
    let root = tempfile::tempdir().unwrap();
    let store = ArtifactStore::new(root.path()).unwrap();
    for (bytes, hash) in [
        (4, HELLO_HASH),
        (6, HELLO_HASH),
        (5, &"0".repeat(64)),
        (MAX_ARTIFACT_BYTES + 1, HELLO_HASH),
        (5, "../outside"),
        (5, "/absolute"),
        (5, &HELLO_HASH.to_uppercase()),
    ] {
        assert!(store.publish(hello_file(), bytes, hash).is_err());
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    }
    let input = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(input.path(), b"hello").unwrap();
    let write_only = std::fs::OpenOptions::new()
        .write(true)
        .open(input.path())
        .unwrap();
    assert!(store.publish(write_only, 5, HELLO_HASH).is_err());
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
}

#[test]
fn symlinks_and_non_regular_files_are_not_assets() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let source = outside.path().join("untouched");
    std::fs::write(&source, b"hello").unwrap();
    symlink(outside.path(), root.path().join("root-link")).unwrap();
    assert!(ArtifactStore::new(root.path().join("root-link")).is_err());
    std::fs::remove_file(root.path().join("root-link")).unwrap();
    symlink(&source, root.path().join(HELLO_HASH)).unwrap();
    let store = ArtifactStore::new(root.path()).unwrap();
    let artifact = Artifact {
        sha256: HELLO_HASH.into(),
        bytes: 5,
    };
    assert!(store.open(&artifact).is_err());
    assert!(store.publish(hello_file(), 5, HELLO_HASH).is_err());
    assert_eq!(std::fs::read(&source).unwrap(), b"hello");
    assert!(root.path().join(HELLO_HASH).is_symlink());
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    std::fs::remove_file(root.path().join(HELLO_HASH)).unwrap();
    std::fs::create_dir(root.path().join(HELLO_HASH)).unwrap();
    assert!(store.open(&artifact).is_err());
}

#[test]
fn directory_handle_stays_anchored_after_root_path_is_replaced() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("root");
    let moved = parent.path().join("moved");
    let store = ArtifactStore::new(&root).unwrap();
    std::fs::rename(&root, &moved).unwrap();
    std::fs::create_dir(&root).unwrap();
    store.publish(hello_file(), 5, HELLO_HASH).unwrap();
    assert!(moved.join(HELLO_HASH).is_file());
    assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
}

#[test]
fn publish_reopen_verify_and_idempotent_replay() {
    let root = tempfile::tempdir().unwrap();
    let store = ArtifactStore::new(root.path()).unwrap();
    let artifact = store.publish(hello_file(), 5, HELLO_HASH).unwrap();
    assert_eq!(artifact.sha256, HELLO_HASH);
    assert_eq!(artifact.bytes, 5);
    drop(store);
    let reopened = ArtifactStore::new(root.path()).unwrap();
    reopened.verify(&artifact).unwrap();
    let mut text = String::new();
    reopened
        .open(&artifact)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "hello");
    assert_eq!(
        reopened.publish(hello_file(), 5, HELLO_HASH).unwrap(),
        artifact
    );
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
}
