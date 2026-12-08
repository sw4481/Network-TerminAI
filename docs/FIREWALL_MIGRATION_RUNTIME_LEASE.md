# Firewall migration runtime ownership lease

## Frozen API and integration contract

`runtime_lease::Lease::acquire(db_path: &std::path::Path) -> Result<Lease, LeaseError>`

`LeaseError` is `Busy | Unsupported | Unavailable`, with fixed, path-free Display/Debug messages and no raw I/O source. `Lease` has private fields, opaque Debug, no Clone/Serialize implementation, and owns one standard-library File. There are no unsafe Send/Sync implementations.

This standalone module is deliberately not registered or wired into the application in this change. A later native facade must acquire it before start/mutation and retain it for the entire runtime **and every owned worker/task**, e.g. a shared `Arc<Lease>` cloned into each task before launch. Dropping only a facade handle must not release an active worker's ownership. Any acquire failure disables that facade's start/mutations; it must not interrupt another process's persisted rows.

The guard is only an advisory ownership lease among cooperating native callers. It grants neither source access nor approval, performs no process-tree cleanup, and never queries or mutates recovery/state. An empty in-memory registry is not evidence that another process is dead. The lease must outlive all workers, including termination/reaping by the later controller. CLOEXEC prevents an exec'd child retaining the descriptor; it does not kill that child. A fork-only child can retain the descriptor and must be accounted for by native process management.

## Path, file and platform contract

- Input is the application's **existing native-trusted database path**, not frontend input, a source path, or an arbitrary source-access grant. Only filesystem metadata is consulted; database bytes are never opened/read/written by this module.
- Canonicalize the existing database first; require a regular database file; append the fixed `.firewall-migration.lock` suffix to its complete canonical name. Symlink/relative canonical aliases therefore converge. Separate hardlinked database names are not supported aliases; native configuration must select one canonical database identity.
- On Unix open read/write, create if absent, mode 0600, O_NOFOLLOW, O_CLOEXEC, O_NONBLOCK, without truncation. Validate the opened descriptor is regular, singly linked, effective-UID-owned and exactly mode 0600 (including absence of special bits). FIFO opening cannot block validation. Reject rather than repair unsafe existing files. No chmod, unlink, rename, PID, log, content writes or explicit unlock operation.
- `File::try_lock()` supplies the nonblocking exclusive lease. WouldBlock becomes Busy; Unsupported/ENOSYS/EOPNOTSUPP become Unsupported; other failures are Unavailable. Final File drop releases ownership. The companion inode persists and is reused, including after process exit. Existing companion content is never altered; newly created companions are empty.
- Non-Unix returns Unsupported **before filesystem side effects**. No Windows private-creation/ACL implementation or Windows support claim; the process controller is also Unsupported there.
- Requires an already native-trusted filesystem root/tree and private directory/ACL policy. Mode checks are not an ACL sanitizer, directory confinement, or defense against malicious same-UID renaming/replacement, hostile inherited ACL policy, hardlink changes after validation, or uncooperative processes ignoring advisory locks. No root ownership/permission experiments were performed.
- Lock namespace is independent of Courses (`.courses.lock`). Source pattern: `src-tauri/src/courses/runtime.rs` lines 33–61 canonicalize the native DB and hold a companion File with try_lock; line 85 requires inode persistence. CourseRuntime itself is not reused: constructing it invokes Courses recovery. No Courses recovery, store, controller, flow, database, vault or application wiring changes are part of this lease.

## Behavioral verification

Verified locally on Darwin 27.2.0, Rust 1.97.0, using only private temporary fixtures and the actual test executable as a trusted static helper. Child helpers self-limit to 30 seconds; tool calls were host-limited to 120 seconds. Child RAII kills/reaps only handles this test spawned. No shell-evaluated source helper, network, device, application database or keychain was used.

TDD RED was an actual compiled baseline that opened/held the companion File but omitted locking. `independent_process_and_separate_opens_cannot_bypass` failed with `independent process bypassed owner` (exit 101). It did not fail on missing API/compilation. After implementing locking and validation, all 7 tests passed (6 behavioral cases plus the static-helper entry point):

1. Independent process contention and same-process separate opens cannot bypass ownership.
2. Drop permits reacquisition while inode persists, new file is empty/0600, fixture DB bytes unchanged, Courses lease remains independent.
3. Canonical DB symlink alias shares ownership; task-held Arc survives facade drop and blocks acquisition until task exits.
4. Reject final symlink, directory, FIFO, hardlink and existing 0644 companion; preserve metadata, target bytes and existing companion bytes.
5. Actual exec replacement releases the CLOEXEC descriptor while the exec'd helper remains alive.
6. Errors have fixed path-free messages and no raw error source.

Foreign UID rejection is implemented through descriptor metadata vs geteuid but deliberately not experimentally exercised (no privileged UID experiments). Non-Unix early Unsupported is source-reviewed, not cross-platform OS-tested. No process-tree cleanup or broader application integration is claimed.

Verification used an owned isolated Cargo harness, not root Cargo or an app build. Its lockfile started as a copy of `src-tauri/Cargo.lock`; Cargo pruned it offline for the harness. All 49 dependency package version/source/checksum tuples were checked against the repository lock. Direct dependencies were already-cached libc 0.2.185 and tempfile 3.27.0; no repository dependency/lockfile changes or downloads.

Commands (the temporary manifest was owned by this verification):

```text
cargo test --manifest-path <owned-harness>/Cargo.toml --offline --locked --test runtime_lease -- --nocapture
cargo clippy --manifest-path <owned-harness>/Cargo.toml --offline --locked --test runtime_lease -- -D warnings
rustfmt --edition 2021 --check src-tauri/src/firewall_migration/runtime_lease.rs src-tauri/tests/firewall_migration_runtime_lease_test.rs
```

Tests: 7 passed, 0 failed. Targeted clippy: clean with warnings denied. Only the two owned Rust files were formatted/format-checked. The temporary harness/build outputs were removed after verification; fixtures self-cleaned and owned children were reaped. No commits or app build were run. Integration is intentionally left to subsequent facade work/review.
