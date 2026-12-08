# Native source-flow launch seam

## Scope and frozen API

Only `bootstrap_flow.rs`, the new `firewall_migration_flow_launch_test.rs`, and this document are owned by this change. The existing FLOW document and 15 flow tests are unchanged. No runtime, command registration, controller, vault, repository, migration, Python, Cargo, dependency, or target-authority change is included.

```rust
SourceFlow::start_owned(
    &self,
    start: &bootstrap::Start<'_>,
) -> Result<StartedSource, bootstrap_flow::Error>

StartedSource::attempt(&self) -> &bootstrap::Attempt

SourceFlow::run_started(
    &self,
    started: StartedSource,
    timeouts: controller::Timeouts,
    cancel: Arc<AtomicBool>,
) -> Result<SourceResult, bootstrap_flow::Error>

// Signature and blocking default behavior retained:
SourceFlow::run(
    &self,
    start: &bootstrap::Start<'_>,
    timeouts: controller::Timeouts,
    cancel: Arc<AtomicBool>,
) -> Result<SourceResult, bootstrap_flow::Error>
```

`start_owned` calls the actual bootstrap repository once and retains its exact persisted Attempt. It does not read source/input blobs, unlock/use a key, launch a child, or run analysis. The repository retains existing short transaction, binding validation, ID allocation, and FK discipline. The ticket carries private fields only, has no Clone/Serialize/Deserialize implementation or public constructor, and is consumed by value exactly once. Borrowing/cloning its descriptor does not fabricate or retarget a ticket.

Each flow owns a private `Arc<()>` issuer identity. Tickets retain that identity, and `Arc::ptr_eq` rejects another flow, even one using the same DB. Moving the creating flow or retaining it in Arc does not invalidate its ticket. There is no unsafe code, integer pointer identity, cryptographic capability, schema change, or global registry. This identity is in-process bookkeeping, not approval or OS-process authority.

`run` retains its pre-start cancellation check and delegates through `start_owned` and `run_started`. A pre-cancelled legacy call still creates no attempt. A fresh ticket cancelled before execution stops its exact owned Running attempt and never reaches source/key/process work.

Before source I/O, `run_started` compares the complete actual repository Attempt to the retained ticket and requires Running state. The fetched value is used only for comparison, never adopted. Stale/cancelled/admitted/retried tickets yield `Metadata`; attempted failure recording uses only the ticket's original CAS, reports `NotRecorded` on conflict, and cannot stop a newer owner. Foreign issuer rejection returns `Binding`/`NotStarted` with no Attempt and makes no repository transition. Ordinary errors retain existing source-free Display/Debug codes.

All existing protected reads, zeroizing source/input lifetimes, body gate, output admission, protected publication/readback, and observed finish remain unchanged. No DB guard crosses key, file, or process I/O. The validation read is not a cross-process lease or atomic exclusion against subsequent cancellation; existing owned admission/finish CAS remains authoritative.

## Native embedding boundary

Future runtime code should retain the creating flow, copy only selected source-free identity fields (project/job/attempt/generation) into its native IPC DTO, register the exact cancellation-map identity, and move the ticket into `spawn_blocking`. It must not accept a reconstructed ticket or whole native Attempt from the frontend. The blocking helper does not schedule work, register cancellation, provide an IPC endpoint, or implement a generic queue/factory.

Dropping an unused ticket does not stop the attempt, assert child creation, record cleanup, or auto-run anything. Persisted Running can remain observational after a crash. Native-runtime cross-process lease/recovery belongs to a separate owner. Existing FLOW trust, worker-TCB, cleanup-observation and platform limitations still apply.

## Verification and proof limits

Compiling behavioral RED: the new identity/persistence test compiled against an owned-failure `start_owned` stub, then failed at its start result with `FW_FLOW_METADATA`: **0 passed / 1 failed**. A prior private-directory fixture failure (`FW_STORAGE_ROOT`) is explicitly excluded from RED. Missing methods or negative trait-compilation checks are not counted as behavioral RED.

Final dedicated GREEN: **7 passed**, comprising six behavioral tests and one static API regression check:

- Actual start returns one persisted Running identity/attempt before execution; moving the ticket to a native thread completes the same job/attempt/generation, not a second job. Installed Python discovery succeeds, and the legacy `run` then independently creates/completes one fresh job.
- Pre-execution cancellation with the fixture vault locked records only owned cancellation and no cleanup observation.
- Actual repository cancellation, cancellation followed by retry, and separate output admission make tickets stale; execution rejects before locked-source access and leaves the current repository value unchanged.
- A distinct flow sharing the same database rejects the ticket without disclosing an Attempt or changing state.
- With the vault locked and protected directory removed after flow construction, start still returns an identity. Dropping it leaves exactly one observational Running attempt with no cleanup observation.
- Dependency-free ambiguity checks fail compilation if Clone, Serialize, or Deserialize is added to StartedSource. Normal move consumption and private fields are Rust API constraints, not runtime authorization claims.

The stale-admission fixture uses actual `admit_output`. Exploratory direct-row mutation was rejected by frozen immutable triggers; no trigger bypass or repository change was made.

Unchanged frozen flow suite: **15 passed**, including installed-worker discovery/assessment, cancellation/retry races, body/protected-byte gates, observed finish, retained evidence and cleanup limitations. The new test includes the unchanged leaf-module test file; filters run the seven launch tests and fifteen existing tests separately. This is not a rerun or certification of the broader previously reported native aggregate.

Owned harness: `/var/folders/9g/wq8jzzxx40n7zdntcl67t8x00000gn/T/fw-flow-launch-_9pftvrm`. Its cached lockfile's **113 external package versions/checksums** matched root `src-tauri/Cargo.lock`. All Cargo calls used this manifest, its own target, `--offline --locked`, and an independent Python host `subprocess.run(timeout=120)` guard. Existing trusted fake peers retain their independent 30-second self-limit; no new peers were needed. Controller deadlines remained enabled.

```sh
cargo test --manifest-path "$HARNESS/Cargo.toml" --offline --locked 'launch::'
cargo test --manifest-path "$HARNESS/Cargo.toml" --offline --locked 'existing::tests::'
cargo clippy --manifest-path "$HARNESS/Cargo.toml" --offline --locked --all-targets -- -D warnings -A clippy::type_complexity
rustfmt --edition 2021 --check --config skip_children=true \
  'src-tauri/src/firewall_migration/bootstrap_flow.rs' \
  'src-tauri/tests/firewall_migration_flow_launch_test.rs'
```

Each Cargo command additionally sets `CARGO_TARGET_DIR=$HARNESS/target`. The tuple-complexity allowance is inherited from the frozen harness for pre-existing metadata tuples. Clippy and targeted formatting passed. Fixtures use actual migrations, Store/Service, memory-only synthetic vault keys, and isolated SQLite (new launch fixtures use SQLite memory); source/result bytes never use plaintext temporary files. No app DB, keychain, network/device, install, shared target, root Cargo/root formatter, app build, subdelegation, commit, or push was used. No UI/runtime/live-device/other-platform certification is claimed.

Source/test frozen after these checks. Owned build output is removed; only the small manifest, lockfile and verification proof remain. Other owners' harnesses and targets are untouched.
