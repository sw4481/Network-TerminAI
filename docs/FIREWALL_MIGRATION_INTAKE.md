# Native Selected-Source Intake Core

## Scope and native API

This is an unwired Unix intake core, not an OS chooser, Tauri command, UI facade, source-authentication service, parser or job launcher. Only the new intake module, dedicated test and this note belong to this change. Existing modules, APIs, tests, migrations, Cargo files, runtime/controller, Python, vault and commands are unchanged.

```rust
Intake::new(
    db: Arc<parking_lot::Mutex<rusqlite::Connection>>,
    blobs: files::Store,
    vault: Arc<VaultLock>,
    lease: Arc<runtime_lease::Lease>,
) -> Result<Intake, intake::Error>

Intake::import(
    &self,
    selection: Option<SelectedSource>,
    envelope_id: &str,
    cancel: &AtomicBool,
) -> Result<Option<ImportedSource>, intake::Error>
```

`SelectedSource` has a private path, no Clone/Deserialize/Debug, and only the crate-native `from_native_selection(PathBuf)` constructor. That constructor is a future **trusted Rust chooser callback** seam, not proof that such a callback or trusted-window guard exists today. Frontend paths/strings must NEVER be passed through it. The actual OS dialog, native issuer/window checks and IPC boundary remain separately reviewed work. A path, Rust/schema shape or valid ID is not appliance/operator/approval authority.

`ImportedSource` has private fields and only borrowed ID/hash getters plus `byte_length()`. Its Debug is a fixed code. It contains no path, filename or body. It is a protected original-byte-container receipt, NOT a complete/effective/authentic core SourceSnapshot. The later native facade may use its references to call the existing owned-start flow once; intake starts no child, discovery, revision or execution job.

## Preconditions and trusted computing base

- One native-trusted connection Arc, already migrated with actual V0041/V0110/V0111/V0112 and foreign keys enabled. Intake constructs both Store and Service from that one connection; callers cannot inject a mismatched Service. Native embedding must preserve FK discipline and database access integrity.
- A previously validated native `files::Store`, the **same live application `Arc<VaultLock>`**, and a live `Arc<Lease>` for the matching DB/profile. Intake retains the lease for its entire lifetime, including every read/publication/error return. The native caller establishes that lease/profile match; a Lease does not certify a source, issuer, appliance, approval, absence of descendants or DB-to-source relationship.
- `envelope_id` is an exact native-selected existing Envelope ID, not an active-vault fallback or FW identifier. Existing vault IDs may contain punctuation forbidden in FW IDs. Intake queries only exact Envelope existence, then checks the exact unlocked key through `with_key` without copying it. It uses only the existing root-key version **1**, fixed in native code before project creation; there is no caller-selected version, invented generation or alternative-key fallback. V0041 has no Envelope key-generation column; no version-2 support is claimed.
- No DB guard is held across source/blob I/O or `with_key`. The existence/unlocked checks and project insertion are not one atomic vault/filesystem transaction. A racing lock/storage failure can leave protected partial metadata, intentionally retained rather than erased or rebound.
- This blocking API needs a separately reviewed native scheduling boundary before UI use. Non-Unix constructor/import return Unsupported without intake DB/file/key side effects. No Windows runtime certification or fallback launcher is claimed.

## Ordered handling

1. On Unix `None` returns `Ok(None)` immediately: no source/key lookup, project, owner, artifact, snapshot history or key reference. Constructor validation/lease acquisition are separate native setup, not selection side effects.
2. Check cancellation. Inspect selected original with `symlink_metadata`; require a regular file and advertised size at most **268435412**. Open read-only with final-component `O_NOFOLLOW`, `O_CLOEXEC`, `O_NONBLOCK`. Nonblocking avoids FIFO-open hangs if replaced between inspection and open. Require descriptor metadata to be regular and bounded; compare device/inode/length/mtime (including nanoseconds) with pre-open observation.
3. Read from that pinned descriptor in fixed **65536-byte chunks** into Zeroizing buffers, checking cancellation each iteration. Enforce the same fixed actual-byte limit while reading, consuming at most one overflow byte before rejecting growth. Observe length/mtime again at EOF and require actual read length to match. This detects observed changes, not atomic filesystem snapshotting: same-size changes with restored timestamps or changes after the final observation are not disproved. Original permissions/owner are not rewritten; ancestors are not claimed symlink-free.
4. Require nonempty/non-whitespace UTF-8 without NUL before persistent state. Compute SHA-256 from actual retained bytes. This is only reasonable text screening: no FortiOS header/default guesses, appliance authentication, config validity, decryption, archive handling or execution. ASCII encrypted/unknown text can pass screening; grammar remains the trusted worker's responsibility.
5. Check exact existing/unlocked Envelope. Generate three native random UUID-simple FW-safe IDs. Create project with existing Envelope FK/version 1; reserve snapshot owner. No inventory, revision, complete SourceSnapshot or approval is fabricated.
6. Publish exact bytes with actual Service as snapshot-owned `source_text`, generic artifact version 1, no execution Job. Perform authenticated Service readback, exact byte/hash/length comparison, cancellation check and actual `record_snapshot`. Return receipt only after success.

No production source/result plaintext file is written. Original selected inputs are read-only. The only persisted body is the existing protected AEAD artifact. Source/path/filename and underlying OS/SQLite/storage diagnostics are never logged, emitted in ordinary errors/events, or passed as argv/environment. SQLite receives only native IDs, Envelope references and byte/hash metadata through existing APIs. Zeroizing wipes active buffers on ordinary drop; this is not an OS swap/core-dump/allocator-remnant erasure or bounded-RSS guarantee.

## Errors and retained partials

Display and Debug are closed source-free codes: `FW_INTAKE_UNSUPPORTED`, `CANCELLED`, `FILE`, `TOO_LARGE`, `CHANGED`, `TEXT`, `ENVELOPE`, `LOCKED`, `METADATA`, `STORAGE` (each with the `FW_INTAKE_` prefix). Service cancellation/lock are preserved as intake categories; other Service failures collapse to Storage. Underlying exception strings are discarded.

Dismissal, rejected files/text, observed cancellation during reading and initially/pre-create-observed locked/missing keys create no project or key reference. After creation, cancellation, key races and metadata/blob failures retain whatever project/owner/reservation/ciphertext/descriptor/history reached durable storage. Failure does not return an ImportedSource receipt and does not claim whether an uncertain SQLite commit happened. Native inspection of existing metadata is needed to identify/reconcile partials; no automatic retry, reconstruction, adoption, unpin, delete or fake snapshot occurs. Reopen alone performs no work. Existing pending-delete/reference protections remain the only deletion path; retained metadata is not claimed erased or automatically recoverable.

## Dedicated verification and freeze

Tests include actual leaf Store/Service/files/AEAD/VaultLock/runtime Lease, actual V0041/110/111/112, isolated file SQLite, and an in-memory VaultLock with a synthetic supplied key. They never unlock the application vault or call OS keychain. The test-owned private-inputs directory holds **synthetic original selected files**, not staging written by production code. A success scan excludes only that original and checks all other fixture files for both config and malicious-filename sentinels; returned Debug/error text is source-free.

Behavioral RED: the compiling stub returned `Ok(None)` for selected input. `success_records_actual_bytes_without_plaintext_staging` failed **0 passed / 1 failed** on its receipt unwrap (not a missing module/function). The real implementation subsequently passed. An unnecessary fixture call to the broader VaultStore DTO reader was removed because that reader requires a later `auto_unlock` column absent from the deliberately exact V0041 fixture; it was a fixture setup failure, not another behavioral RED or a production schema change.

Final dedicated GREEN: **15 tests**, including dismissal; empty/whitespace/invalid-UTF8/NUL; missing/directory/FIFO/final symlink/oversize; regular-to-FIFO replacement; unchanged original/permissions; exact actual hash and protected readback/history; no revision or jobs; exact Envelope/no unlocked-other fallback; lock immediately before creation; cancellation before/mid-loop; deterministic observed size/mtime changes; real sparse-file growth beyond the fixed bound; post-create/post-publication lock races; actual protected-root write failure; snapshot-record transaction failure with retained finished ciphertext on reopened SQLite; and lease contention throughout the operation and core lifetime. Test-only closure hooks are cfg(test), no public limit override or production abstraction.

Owned harness: `/var/folders/9g/wq8jzzxx40n7zdntcl67t8x00000gn/T/fw-intake-owned.p4dk48ad`, with a private target directory. Every external locked version/source/checksum was compared as a subset of `src-tauri/Cargo.lock`: PASS. Existing dependencies only; no dependency changes, resolution, install or network.

```sh
CARGO_TARGET_DIR=<owned>/target cargo test --manifest-path <owned>/Cargo.toml --offline --locked
CARGO_TARGET_DIR=<owned>/target cargo clippy --manifest-path <owned>/Cargo.toml --offline --locked --all-targets -- -D warnings -A clippy::type_complexity
rustfmt --edition 2021 --check --config skip_children=true src-tauri/src/firewall_migration/intake.rs src-tauri/tests/firewall_migration_intake_test.rs
```

Each Cargo invocation has an independent 120-second host subprocess guard. The Clippy type-complexity allowance is for existing Store metadata; the test module narrowly allows existing vault `too_many_arguments`. No intake warning suppression except the deliberately unmounted crate-native chooser constructor's dead-code annotation.

Source and dedicated tests are frozen after final dedicated test/Clippy/owned-format checks for main's independent review/aggregate. This author does not claim the earlier main aggregate or OS-dialog/UI/app/device/Windows verification. Only owned target build output is removed, retaining a small manifest/lock/proof. No existing file edits, root Cargo, root formatter, app build, subdelegation, commit or push.
