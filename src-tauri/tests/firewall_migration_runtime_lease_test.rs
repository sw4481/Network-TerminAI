#![cfg(unix)]
#[path = "../src/firewall_migration/runtime_lease.rs"]
mod runtime_lease;
use runtime_lease::{Lease, LeaseError};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::fs::{symlink, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc},
    time::Duration,
};

struct Fixture(tempfile::TempDir, PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let db = root.path().join("native.db");
        fs::write(&db, b"fixture database bytes").unwrap();
        Self(root, db)
    }
    fn lock(&self) -> PathBuf {
        let mut p = self.1.clone().into_os_string();
        p.push(".firewall-migration.lock");
        p.into()
    }
}
struct OwnedChild(Child);
impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn child(mode: &str, db: &Path) -> OwnedChild {
    OwnedChild(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "static_helper", "--nocapture"])
            .env("LEASE_TEST_MODE", mode)
            .env("LEASE_TEST_DB", db)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}
fn ready(child: &mut OwnedChild) {
    let stdout = child.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line.unwrap() == "READY" {
                let _ = tx.send(());
            }
        }
    });
    rx.recv_timeout(Duration::from_secs(30))
        .expect("owned child ready");
}

// Only trusted static branches are executed. Each child self-limits even if its parent fails.
#[test]
fn static_helper() {
    let Ok(mode) = std::env::var("LEASE_TEST_MODE") else {
        return;
    };
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(30));
        std::process::exit(91);
    });
    let db = PathBuf::from(std::env::var_os("LEASE_TEST_DB").unwrap());
    match mode.as_str() {
        "busy" => assert!(matches!(Lease::acquire(&db), Err(LeaseError::Busy))),
        "hold" => {
            let _lease = Lease::acquire(&db).unwrap();
            println!("READY");
            std::io::stdout().flush().unwrap();
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).unwrap();
        }
        "exec" => {
            use std::os::unix::process::CommandExt;
            let _lease = Lease::acquire(&db).unwrap();
            let error = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "static_helper", "--nocapture"])
                .env("LEASE_TEST_MODE", "hold_without_lease")
                .exec();
            panic!("static exec failed: {}", error.kind());
        }
        "hold_without_lease" => {
            println!("READY");
            std::io::stdout().flush().unwrap();
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).unwrap();
        }
        _ => panic!("unknown static helper"),
    }
}

#[test]
fn independent_process_and_separate_opens_cannot_bypass() {
    let f = Fixture::new();
    let _lease = Lease::acquire(&f.1).unwrap();
    let mut other = child("busy", &f.1);
    assert!(
        other.0.wait().unwrap().success(),
        "independent process bypassed owner"
    );
    assert!(matches!(Lease::acquire(&f.1), Err(LeaseError::Busy)));
}

#[test]
fn inode_persists_empty_database_unchanged_and_courses_namespace_separate() {
    let f = Fixture::new();
    let mut courses = f.1.clone().into_os_string();
    courses.push(".courses.lock");
    let courses = fs::File::create(PathBuf::from(courses)).unwrap();
    courses.try_lock().unwrap();
    let lease = Lease::acquire(&f.1).unwrap();
    let before = fs::metadata(f.lock()).unwrap();
    assert_eq!(before.mode() & 0o7777, 0o600);
    assert_eq!(fs::read(f.lock()).unwrap(), b"");
    drop(lease);
    let _next = Lease::acquire(&f.1).unwrap();
    let after = fs::metadata(f.lock()).unwrap();
    assert_eq!((before.dev(), before.ino()), (after.dev(), after.ino()));
    assert_eq!(fs::read(&f.1).unwrap(), b"fixture database bytes");
}

#[test]
fn native_alias_and_task_arc_retain_ownership() {
    let f = Fixture::new();
    let alias = f.0.path().join("native-alias");
    symlink(&f.1, &alias).unwrap();
    let facade = Arc::new(Lease::acquire(&alias).unwrap());
    let task = facade.clone();
    let (tx, rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _task = task;
        rx.recv_timeout(Duration::from_secs(30)).unwrap();
    });
    drop(facade);
    assert!(matches!(Lease::acquire(&f.1), Err(LeaseError::Busy)));
    tx.send(()).unwrap();
    worker.join().unwrap();
    let _next = Lease::acquire(&f.1).unwrap();
    assert!(!f
        .0
        .path()
        .join("native-alias.firewall-migration.lock")
        .exists());
}

#[test]
fn rejects_unsafe_existing_inodes_without_modification() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    for kind in ["symlink", "directory", "fifo", "hardlink", "permissions"] {
        let f = Fixture::new();
        let target = f.0.path().join("target");
        fs::write(&target, b"untouched").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
        match kind {
            "symlink" => symlink(&target, f.lock()).unwrap(),
            "directory" => fs::create_dir(f.lock()).unwrap(),
            "fifo" => {
                let p = CString::new(f.lock().as_os_str().as_bytes()).unwrap();
                assert_eq!(unsafe { libc::mkfifo(p.as_ptr(), 0o600) }, 0);
            }
            "hardlink" => fs::hard_link(&target, f.lock()).unwrap(),
            "permissions" => {
                fs::write(f.lock(), b"keep").unwrap();
                fs::set_permissions(f.lock(), fs::Permissions::from_mode(0o644)).unwrap();
            }
            _ => unreachable!(),
        }
        let before = fs::symlink_metadata(f.lock()).unwrap();
        assert!(
            matches!(Lease::acquire(&f.1), Err(LeaseError::Unavailable)),
            "accepted {kind}"
        );
        let after = fs::symlink_metadata(f.lock()).unwrap();
        assert_eq!(
            (before.ino(), before.mode(), before.len(), before.nlink()),
            (after.ino(), after.mode(), after.len(), after.nlink())
        );
        assert_eq!(fs::read(&target).unwrap(), b"untouched");
        if kind == "permissions" {
            assert_eq!(fs::read(f.lock()).unwrap(), b"keep");
        }
    }
}

#[test]
fn exec_child_does_not_inherit_lease() {
    let f = Fixture::new();
    let mut process = child("exec", &f.1);
    ready(&mut process);
    let _lease = Lease::acquire(&f.1).expect("exec retained lock fd");
    writeln!(process.0.stdin.as_mut().unwrap(), "exit").unwrap();
    assert!(process.0.wait().unwrap().success());
}

#[test]
fn errors_do_not_disclose_paths_or_io_sources() {
    let f = Fixture::new();
    let e = Lease::acquire(&f.0.path().join("private-missing")).unwrap_err();
    assert_eq!(e, LeaseError::Unavailable);
    assert_eq!(format!("{e:?}"), "Unavailable");
    assert_eq!(e.to_string(), "firewall migration ownership unavailable");
    assert!(std::error::Error::source(&e).is_none());
    assert_eq!(
        LeaseError::Unsupported.to_string(),
        "firewall migration ownership unsupported"
    );
}
