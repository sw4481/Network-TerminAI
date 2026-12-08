# Native Source-Job Composition

## Scope and freeze

`src-tauri/src/firewall_migration/bootstrap_flow.rs` is one reusable synchronous native coordinator, not a queue, worker abstraction or application mount. Source and tests are frozen for main's independent aggregate/review after the dedicated checks below. No existing module, API, test, migration, Cargo file, Courses implementation, Python implementation, command or runtime wiring was changed.

It composes the actual frozen bootstrap repository, metadata Store, protected Service, Controller, protocol and native root/binding gate. There are no source/result plaintext tempfiles, caller-provided commands, source-JSON grants, execution jobs, invented discovery revisions or target-readiness claims. Discovery needs no revision; analyze uses actual protected inputs and an explicit parent CAS, including `None/0`.

## Native API

```rust
SourceFlow::new(
    conn: Arc<parking_lot::Mutex<rusqlite::Connection>>,
    blobs: files::Store,
    vault: Arc<VaultLock>,
    controller: Controller,
) -> Result<SourceFlow, bootstrap_flow::Error>

SourceFlow::run(
    &self,
    start: &bootstrap::Start<'_>,
    timeouts: controller::Timeouts,
    cancel: Arc<AtomicBool>,
) -> Result<SourceResult, bootstrap_flow::Error>
```

The constructor creates both repositories from **one connection** and creates Service from that same metadata Store. The caller cannot accidentally supply a Service backed by another DB. SQLite must already have actual V0041/V0110/V0111/V0112 migrations and foreign keys enabled; the constructor does not migrate, import, resume or repair anything. Native embedding must maintain FK discipline and trusted configuration.

The validated files Store and actual Controller are supplied by trusted native configuration. The embedding must attest the interpreter, ancestors, installed package and environment policy and preserve exclusive controller child-reaping ownership. Basic Controller path checks are not runtime/package attestation. There is no interpreter-path or arbitrary argv override on SourceFlow, and none of its native inputs is an IPC/UI/source-data capability. Public Rust data values are not unforgeable issuer certificates.

`SourceResult` contains:

- `attempt: bootstrap::Attempt`: the exact successful observed-finish return value;
- `artifact: analysis_protocol::ArtifactRef`: the protected published artifact ID, SHA and length;
- `cleanup: bootstrap::CleanupObservation`: actual successful controller cleanup facts, durably retained with finish.

No boolean substitutes for these facts. Result Debug emits only `FW_FLOW_SOURCE_RESULT`; Error Display/Debug emits only its owned `FW_FLOW_*` code. Error contains `code`, `stop: StopOutcome` and `attempt: Option<Box<Attempt>>`, holding only the last locally owned CAS value or the exact returned stopped value, never a fetched newer retry. The boxed metadata keeps the error value small.

## Ordered exchange

1. Check cancellation, then call actual `start_bootstrap`. Retain the returned exact owned Attempt. Bootstrap verifies immutable history/source/input references and initial analyze parent state.
2. Reload source and optional input metadata through the shared native Store. Require exact project, snapshot owner/kind, role, generic artifact version 1, finished state and project envelope/key reference; reject execution-attempt bindings. Source hash/length must equal the owned Attempt. Call actual `Service::read`, then recheck actual plaintext SHA/length against the metadata. IDs and actual protected input refs, not worker-selected hashes, supply protocol expectations.
3. Compute `SourceBinding::from_source`. For analyze, call `AssessmentBinding::from_inputs` with actual protected bytes and actual `ArtifactRef`; this binds actual SHA/length, semantic version 1/2, selected context and scope. No fake complete SourceSnapshot or approval is constructed.
4. Construct Identity exclusively from the native Attempt. Purpose/format are closed mappings of its Kind. Hello uses the actual source/input refs and **`Attempt.output_artifact_id`** on wire. Distinct `output_slot_id` remains local.
5. Call actual `Controller::begin` with original source/input bytes. Controller launches its fixed private worker under `-I -B -u`, validates ready before disclosure and transmits the bounded bodies. Source/input `Zeroizing` buffers are dropped immediately after begin returns successfully; on error their normal scope drop still wipes the buffers. Only necessary source and assessment bindings survive.
6. `receive_header` validates the actual private control phase before B is read. Compare native planned artifact ID/format, then call atomic `admit_output` with sequence 1 and the **stored local slot ID**, announced SHA/length and exact native attempt identity. Replace the locally owned Attempt with the returned publishing CAS value. No latest-attempt fetch occurs.
7. Consume actual `read_output`: bounded actual B bytes, computed SHA, completed sequence 2/digest, exact EOF, successful numeric leader exit, group signal attempt and leader reap must all succeed. Cleanup errors, nonnumeric signal exit, truncation, extra data and nonzero success-flow exit yield no accepted result.
8. Compare actual Received identity/output, then run native `gate_output` on the exact received bytes with source and protected assessment bindings. Discovery requires semantic v1; assessment v1/v2 is selected by protected inputs, not output. Strict roots/bindings/read-only flags are required. The gate returns a borrow of the **same bytes**, never a normalized serialization.
9. Require the exact already-reserved output artifact metadata still be reserved with the admitted SHA/length. Publish those exact bytes via actual Service using native snapshot ownership, native output ID/role, generic artifact `format_version=1` and `expected execution Job=None`. Semantic body version 1/2 is separately enforced by the body gate; it is not an artifact-envelope version.
10. Perform actual authenticated `Service::read` and exact byte/hash/length readback. Recheck cancellation. Exhaustively map actual controller GroupSignal to bootstrap GroupSignal. Only actual successful `read_output` supplies the leader-reaped invariant; set `leader_reaped=true` on that path alone.
11. Call `finish_output_observed` with the **owned post-admission Attempt**, exact artifact/hash, completed sequence 2 and observation. Its transaction revalidates active project, original bindings, analyze parent and current attempt CAS. Only its return value becomes `SourceResult`.

All DB work uses short actual repository calls. No DB guard is held across process operations, blob I/O or `with_key`. Controller's wall budget spans its exchange including admission gap; it is not a new hard deadline for all preprocessing, parsing, crypto, disk operations or uninterruptible kernel behavior. Future UI/IPC use must offload this blocking API.

## Trusted computing base and cleanup limits

The fixed trusted installed Python worker remains TCB for **full nested schema validation, canonical projection and reprojection from original source**. The native gate is not an independent full semantic, provenance, coverage or original-source proof. Replaced/malicious trusted worker code can fabricate nested content that the deliberately root-only native gate cannot disprove. Static fake peers in tests exercise this boundary; their synthetic root evidence is not claimed to be full-schema output.

Protected context/scope bindings are not operator approval. Neither a result nor its persisted IDs/digests grants target execution, conversion approval, mutation authority, deletion authority or operator provenance.

`PermissionUnconfirmed` may accompany a valid read-only result after leader reaping. Its exact observation is durable, with `FW_BOOTSTRAP_CLEANUP_UNCONFIRMED`. **Delivered, Absent and PermissionUnconfirmed all leave descendant cleanup unconfirmed.** Even Delivered is not a tree-gone certificate. An absent cleanup row means UNKNOWN; failed validation or finish may conservatively leave no row even if transport reaped the leader. No error path invents a successful observation.

Controller is the reviewed Unix-only intermediate. Non-Unix/Windows remains explicit `Unsupported`, without a fallback process launcher. These macOS tests establish neither Linux nor Windows runtime certification, sandbox containment, package security, escaped-descendant termination, performance/RSS bounds nor real-device behavior.

## Failure, competing ownership and restart

| Flow code | Owned terminal state when stop CAS succeeds |
|---|---|
| Cancelled | Cancelled |
| Binding / Body / Worker | Failed: definite rejected input/binding/body/transport/worker outcome |
| Metadata / Locked / Publication / Interrupted / Unsupported | Interrupted: incomplete/unavailable local processing or competing admission/finish state; not manager-write uncertainty |

Raw underlying error/path/body strings are discarded. Metadata includes parent/CAS/state rejection and unavailable metadata; it is deliberately not claimed to identify the competing actor. Startup, I/O, timeout and controller cleanup errors are interruption, not successful cleanup. Controller Input/State misuse is a binding failure, not a worker semantic verdict.

- `StopOutcome::NotStarted`: no owned Attempt was returned. Constructor/start/cancel failure is reported without trying to stop somebody else's state. Metadata commit uncertainty is not resolved by guessing or restarting.
- `Recorded`: `stop` succeeded against the exact locally owned pre- or post-admission Attempt, and Error contains that exact stopped value.
- `NotRecorded`: the exact stop CAS/storage call failed. The coordinator retains its last owned value, does **not** reload latest and stop it, and does not assert the current DB state. External cancellation/retry may have won; a newer retry is untouched.

Reservations, bindings, published ciphertext and known descriptors are never erased or rebound on error. A parent advance or external stop/retry can leave an old protected artifact finished while its bootstrap result is rejected. Pending deletion can reject new publication/finish. Protected publication is evidence, not permission to win a result.

No auto-finish, metadata replay, blob regeneration, scan/adoption, execution, GC, deletion or retry loop exists. Reopen uses existing metadata queries and leaves incomplete rows as they are. A crash can leave running/publishing/interrupted metadata, reserved blobs or published evidence requiring separate reviewed reconciliation; the coordinator does not claim a manager write was attempted or uncertain. External native cancellation should use the exact stop CAS for a durable competing transition; the AtomicBool supplies cooperative observation, not an atomic transaction with final SQLite finish. Clearing an observed cancellation flag is unsupported caller behavior.

## Dedicated verification

`src-tauri/tests/firewall_migration_bootstrap_flow_test.rs` includes actual leaf modules, actual migrations and actual Store/Service/crypto/VaultLock with isolated private file SQLite and in-memory fixture keys. It never uses macOS keychain, application data, devices or imported configurations. Static source bytes go directly to Service encryption; no source/result plaintext tempfile is created. All fixture files, including SQLite and protected blobs, are checked for the configuration sentinel; ordinary returned errors are source-free.

TDD tracer: compiling SourceFlow stub returned an owned failure; the discovery behavior failed **0 passed / 1 failed** at the expected result unwrap. An earlier fixture import compilation error is not counted as RED. Actual implementation then passed installed-worker discovery, followed by semantic v1/v2 assessment with protected inputs and explicit initial parent CAS.

Final dedicated GREEN: **15 tests**, including table-driven invalid slot/role/header hash, source binding/length/version/read-only flags/root, actual body hash, completion, truncation, trailing data, nonzero and signal exits; protected assessment version/context/scope; exact noncanonical-byte retention; cancellation after admission; locked source/key; unwritable owned artifact directory; stale-owner cancellation/retry races; late old publication; parent advancement; pending deletion; finish-transaction failure; retained evidence/reopen/no auto-finish; and actual macOS PermissionUnconfirmed persistence/warning. The parent-advance test uses an actual protected synthetic revision byte-container plus actual native `append_revision` solely to mutate parent CAS, not a purported valid conversion/approval. Happy source flows invent no revision.

Each process suite invocation has an independent 120-second Python host guard; trusted code-only fake peers independently self-limit at 30 seconds. Controller deadlines remain enabled. No test signals an unowned process. The unwritable-directory test is a deterministic local file-publication failure, not a simulation of full disk or power loss. Successful transport does not let the deliberately failing cleanup-insert transaction finish; the protected artifact remains queryable after reopening, without a result or observation.

Owned harness: `/tmp/t03-bootstrap-flow.oHX2rX`, with its own `target`. All external package versions **and checksums** in its cached lockfile were compared against `src-tauri/Cargo.lock`: PASS. No dependency resolution/install/network or shared-target access was used.

Final commands (each Cargo call wrapped by `python3 -I` subprocess `timeout=120`, with `CARGO_TARGET_DIR` set to the owned target):

```sh
CARGO_TARGET_DIR=/tmp/t03-bootstrap-flow.oHX2rX/target cargo test --manifest-path /tmp/t03-bootstrap-flow.oHX2rX/Cargo.toml --offline --locked
CARGO_TARGET_DIR=/tmp/t03-bootstrap-flow.oHX2rX/target cargo clippy --manifest-path /tmp/t03-bootstrap-flow.oHX2rX/Cargo.toml --offline --locked --all-targets -- -D warnings -A clippy::type_complexity
rustfmt --edition 2021 --check --config skip_children=true 'src-tauri/src/firewall_migration/bootstrap_flow.rs' 'src-tauri/tests/firewall_migration_bootstrap_flow_test.rs'
```

The type-complexity allowance matches the existing project policy for pre-existing metadata tuples, not a new flow exemption. Initial Clippy identified a large Error containing inline Attempt; boxing the optional owned Attempt resolved it without lint suppression. Initial file-failure fixture used 0755, which correctly did not revoke write access through the anchored directory; 0500 exercised the intended real write failure.

Final dedicated tests, strict Clippy and targeted formatting passed before source/test freeze. Main owns the independent aggregate of the previously frozen native/Python suites; this author did not rerun it or claim those totals. Owned build output is removed after checks, retaining only the small manifest/lock/proof. No root Cargo command, app build, root formatter, existing-test edit, runtime mount, subdelegation, commit or push was performed. Future OS chooser/UI/IPC/runtime wiring, target capabilities, broader recovery and Windows process support remain separate work.
