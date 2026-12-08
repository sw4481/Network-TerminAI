# Native source-job runtime core

## Scope and API freeze

This feature-only core owns `runtime.rs`, `firewall_migration_runtime_test.rs`, and this document. It is deliberately **not registered in mod.rs, Tauri, IPC, commands, navigation, or UI**. Existing frozen flow/controller/vault/store/lease APIs and tests remain unchanged. No generic scheduler, factory trait, protected-inventory read endpoint, approval, target work, startup interruption, recovery, or replay is added.

```rust
Runtime::new(
    db: Arc<parking_lot::Mutex<rusqlite::Connection>>,
    files: files::Store,
    vault: Arc<VaultLock>,
    controller: Controller,
    lease: Arc<runtime_lease::Lease>,
) -> Result<Runtime, runtime::Error>

Runtime::start(
    self: &Arc<Self>,
    start: &bootstrap::Start<'_>,
    timeouts: controller::Timeouts,
) -> Result<JobIdentity, runtime::Error>
Runtime::status(&self, id: &JobIdentity) -> Result<Status, runtime::Error>
Runtime::cancel(&self, id: &JobIdentity) -> Result<Cancellation, runtime::Error>
Runtime::shutdown(&self) -> Result<(), runtime::Error>
```

`JobIdentity` contains only `project_id`, `job_id`, `attempt`, `generation`. `Status` contains authoritative persisted `state`, observational `owned` and `cancellation_requested`, optional `result_artifact_id`, and `cleanup: MissingUnknown | Observed(CleanupObservation)`. No process token, source/path, key, body, whole Attempt, or artifact JSON is returned. Error Display/Debug are fixed `FW_RUNTIME_*` codes without underlying error sources. `Cancellation::Requested` is explicitly **not** a persisted Cancelled result.

The constructor builds its bootstrap repository and actual SourceFlow from **one shared connection Arc**. Flow in turn builds its repositories and protected Service from that connection and receives the **same supplied VaultLock Arc**, validated files Store, and actual Controller. Constructor metadata checks do not read source blobs, run workers, or mutate/recover attempts. SQLite migrations V0041/V0110/V0111/V0112 and foreign-key discipline remain native configuration requirements.

## Native trust boundary

The native caller must acquire and attest the lease's DB/profile/root association, use one trusted configuration, attest the interpreter/installed package/ancestors/environment, and preserve Controller's exclusive child-reaping ownership. The constructor cannot derive the DB identity from the Connection or Lease and does not pretend to validate their association. Shared Arc values and native Rust types are not frontend capabilities or approval certificates. Multiple runtimes deliberately sharing the same lease would each have their own one-job bound; trusted embedding must not use that to bypass its policy.

Non-Unix construction/start returns Unsupported before runtime metadata or launch effects. The already-supplied native components have their own construction contracts. No unsafe Send/Sync implementation or alternate Windows launcher exists. Only Darwin was exercised.

**Actual Source IPC is still blocked pending a separate navigation/runtime probe.** A main-window CallerPolicy label alone is not sufficient. This change performs no wiring or source-access authorization. The eventual Tauri adapter must keep blocking worker execution off the UI thread; synchronous short SQLite admission/status calls also depend on native DB contention discipline and are not a hard UI latency guarantee.

## Ownership, cancellation, completion

- One mutex-protected feature-only slot stores the exact owned Attempt, monotonic cooperative cancellation flag, and std JoinHandle. This is intentionally one active job per runtime, not a queue. Closing/Busy checks occur before creating another attempt.
- Start calls actual `start_owned` **once**, copies only the four-field identity for its return, and moves the non-Clone ticket into an owned native thread calling actual `run_started`. No second job or reconstructed ticket is created. The slot mutex spans admission/spawn/registration; a very fast worker cannot escape registration or permit concurrent extra admission.
- Runtime and task both retain the Arc lease. The task also retains the creating Runtime/Flow. Dropping every outer/UI Arc cannot release ownership while source work is active. Runtime drop does not join, cancel, interrupt persisted rows, or certify cleanup. A final task-owned runtime may drop on its own thread; its handle detaches without self-joining.
- Spawn failure uses only the exact newly admitted Attempt's stop CAS to record Interrupted, never latest. Its ticket is dropped without source/key/process work, and the empty slot remains reusable. A stop failure returns StopUnrecorded rather than guessing/retrying against latest. No resource-exhaustion experiment is used; the injection is crate-private and cfg(test)-only.
- Status/cancel compare actual `bootstrap.get(project, job)` against the caller's **attempt and generation** before using ownership. They revalidate after possible reaping. Wrong or retried identities return Stale, not a newer attempt's status or cancellation. Missing valid rows return Missing; unavailable/invalid metadata returns Metadata.
- Cancel sets only an existing exact live flag. No live match means NotOwned, including a current retry with an old live task. Neither absence nor lease exclusivity authorizes guessing a PID or stopping an unowned row. Repeated requests while the task remains live return Requested. Persisted state can still be Running/Publishing or even already terminal: Flow owns the stop/finish CAS, and cancellation may lose to finish.
- On explicit native API calls, only a handle whose `is_finished()` is true is eligible for reaping. Its Live slot remains owned until the metadata read and any required exact stop succeed, or the row is established terminal/replaced; only then is it taken and joined. There is **no DB guard across join**, process, file, or key I/O. In-flight handles are never joined. Read/stop errors retain the same slot and report the existing error; a later explicit native API call retries that owned attempt. Persistent DB failure therefore keeps capacity occupied: a deliberate availability tradeoff, not background recovery or automatic restart.
- An ended known-owned task may leave incomplete state after panic or failed flow stop. Only then may the runtime fetch the current row and stop it as Interrupted, requiring the **same project/job/attempt/generation/process token**, active Running/Publishing state, and the repository's exact current-version CAS. It never adopts a retry or rewrites Flow's existing Finished/Failed/Cancelled/Interrupted states. CAS/storage stop failure is StopUnrecorded; ownership evidence remains in Live, not an automatic repair queue. The separate spawn-failure StopUnrecorded identity gap remains deferred.
- Runtime code never formats/logs panic payloads or installs a global panic hook. Joined payloads are discarded. Rust panic=unwind permits lazy finished-thread reaping; panic=abort, process exit, OOM abort, and arbitrary panicking/blocking destructors are not recoverable guarantees. An embedding's existing process-wide panic hook is outside this module and may run before join; this core does not claim to sanitize that hook. Synthetic panic tests use a fixed source-free payload.

`shutdown()` marks closing, sets any existing owned flag, and reaps only already-finished work. It returns without waiting for active work and permanently refuses new starts. Repeated shutdown is allowed. This is **app/profile shutdown**, not tab close. Native callers can poll status/reinvoke shutdown; no detached supervisor or background recovery loop is introduced. Reaping is lazy: finished handles persist until an API call or final runtime drop; unresolved metadata repair errors retain capacity and block admission.

## Restart, result and thread limits

Construct/reopen leaves persisted Running and Publishing rows untouched, unowned, and never orphan-autolaunched. No live entry means **NotOwned/unknown liveness**, even with an exclusive lease. No row, leader, process-group, or tree status is inferred from absence. If all outer Arcs disappear and the last task panics, no surviving runtime performs repair; persisted incomplete state can remain unknown on reopen.

Successful SourceFlow result bytes stay inside the protected pipeline. Status reads the result artifact ID and cleanup observation back from the actual repository. `Observed` preserves the stored leader-reaped and group-signal facts; `CleanupObservation::warning()` remains `FW_BOOTSTRAP_CLEANUP_UNCONFIRMED`. Delivered, Absent, and PermissionUnconfirmed **all** leave descendant cleanup unconfirmed. Missing observation is MissingUnknown, never a cleanup certificate. Error/panic/spawn paths fabricate no observation.

Full nested schema validation, canonical projection, and original-source reprojection remain in the fixed trusted installed Python worker TCB. The native body gate remains deliberately root/binding-only. This runtime does not expand semantic validation, source authorization, sandbox containment, provenance, or target execution authority.

Controller deadlines remain active, but source preprocessing, SQLite, disk, crypto, worker unwinding/Drop, and uninterruptible kernel operations do not acquire a new hard deadline. A genuinely still-running/stuck thread retains capacity and lease; the core cannot safely kill a Rust thread. Shutdown is cooperative, not a hard kernel/process-tree cleanup deadline. A subsequent executable/package/platform/runtime integration review remains necessary.

## TDD and verification

T03 repair regression evidence: the new `firewall_migration_runtime_repair_regression_test.rs` reuses the unchanged runtime harness wiring/cases. A gated pre-I/O panic plus a synthetic SQLite trigger that rejects only Interrupted stops produced compiled behavioral RED: the second start wrongly returned `Ok(JobIdentity)` instead of StopUnrecorded (0 passed / 1 failed). After retaining Live through repair, both new cases pass: persistent stop failure prevents another admission, removing the trigger lets an explicit status call repair the same attempt/token and free capacity, and stale/replaced retry identities never cause a stop of the replacement. Existing runtime cases are unchanged. The isolated `/tmp/terminai-runtime-repair.01NOcY` harness ran offline/locked with all 140 external package tuples matching the root lock: **199 passing test executions**, including the original 12 runtime cases twice (standalone and included), hence 187 distinct cases. Scoped formatting passed. Strict targeted clippy is blocked by the pre-existing `manual_range_patterns` lint at `analysis_body.rs:108`; no out-of-scope change was made. Its own generated target stayed below 1 GiB (peak measured 305664 KiB); system free space stayed above 8 GiB. No full-app, IPC, Windows, or other-OS verification is claimed.

Coordinator verification after the repair freeze: the isolated main harness replaced its standalone runtime target with the new wrapper, which includes all 12 unchanged runtime cases plus 2 regressions. **187 distinct cases passed**, with no duplicate runtime target. Runtime and regression SHA-256 matched the author freeze. Independent static Rust review found no actionable issue; it did not run tests. Main's generated target measured **251 MiB** and was removed after verification, with absence checked; the author's target absence was also checked. Known `strict_body_json` leaf warnings remained unsuppressed. The author's reported pre-existing targeted-Clippy blocker was not independently rerun, and no full-app/all-OS claim is made.

Fixtures use actual SQLite V0041/V0110/V0111/V0112, actual Store/Service/crypto, memory-only synthetic VaultLock keys, private protected directories, actual Lease and Controller, and the actual installed discovery worker. One original fixed trusted fake peer sends ready/valid output admission then waits, independently self-limiting with `signal.alarm(30)`. Only actual Controller-owned child handles/groups are terminated/reaped; no PID discovery or broad kill is used. Source bytes go directly to protected publication, never plaintext source/result tempfiles. Recursive fixture scans include SQLite and protected files and reject the synthetic source sentinel.

**Compiled behavioral RED:** `start` returned the fixed Spawn stub while the full types, constructor, status, and fixtures compiled. `returns_persisted_identity_promptly_and_finishes_same_job` failed at its expected start result: **0 passed / 1 failed**, not a missing API. An earlier fixture module-import compilation error is not RED.

**Final GREEN: 12 tests**, covering:

1. Prompt exact persisted identity while work is gated; Busy creates no extra attempt; actual installed worker finishes the same job/attempt/generation and yields durable result/cleanup.
2. Wrong generation/attempt rejection; repeated pre-source cancellation is Requested while persisted Running, followed by actual Cancelled with unknown cleanup and no locked-source access.
3. Cancellation after actual output admission via the bounded trusted peer.
4. External cancel/retry while old admitted work completes: stale calls reject, current retry is NotOwned, late old completion/shutdown cannot stop it.
5. Reopen leaves both actual Running and Publishing rows unchanged/unowned/unknown, including after shutdown.
6. Injected spawn failure records only new Interrupted attempts, leaves no cleanup, reuses capacity, and succeeds as a start operation even after vault lock/protected-directory removal (no source I/O).
7. Known ended pre-I/O panic is Interrupted only through proven-owned reaping; capacity is reusable.
8. Ended old panic/reaping cannot repair a newer retry; later new admission releases capacity deterministically.
9. Repeated fast terminal failures do not stick Busy or rewrite terminal versions.
10. Shutdown promptly requests cancellation, refuses starts without adding an attempt, and does not join active gated work.
11. Task-held lease blocks separate acquisition after all outer runtime/lease Arcs drop, then permits reacquisition after work ends.
12. Error codes/Debug and error sources are source-free.

Dedicated harness: `/tmp/fw-runtime-core.FbSvht`, with its own target. Its 104 external package name/version/source/checksum tuples exactly match the repository lock. Initial offline lockfile generation selected newer cached transitive versions; that exploratory lock was discarded. The harness was reset from the repository lock and pruned by one offline test call preserving its pinned tuples; all subsequent verification used `--offline --locked`. No repository Cargo/lockfile change, download, install, root Cargo, shared target, root formatter, app build, real application DB, keychain, network/device, subdelegation, commit, or push occurred.

Verification commands (each Cargo/test-process invocation additionally has an independent Python `subprocess.run(timeout=120)` host guard and `CARGO_TARGET_DIR=/tmp/fw-runtime-core.FbSvht/target`):

```text
cargo test --manifest-path /tmp/fw-runtime-core.FbSvht/Cargo.toml --offline --locked
cargo test --manifest-path /tmp/fw-runtime-core.FbSvht/Cargo.toml --offline --locked --lib --no-run --message-format=json
<exact executable returned by Cargo's compiler-artifact message>
cargo clippy --manifest-path /tmp/fw-runtime-core.FbSvht/Cargo.toml --offline --locked --all-targets -- -D warnings -A clippy::type_complexity
rustfmt --edition 2021 --check --config skip_children=true src-tauri/src/firewall_migration/runtime.rs src-tauri/tests/firewall_migration_runtime_test.rs
```

The tuple-complexity allowance is for inherited metadata/harness types; no other lint suppression is added. The explicit test-binary run gives the test process itself a 120-second host guard independently of Cargo and the fake peer's 30-second self-limit. Final dedicated tests, strict targeted clippy, and owned-file formatting passed before source/API/test freeze for main's independent reviews. This is not a rerun or certification of the reported upstream aggregate, UI, navigation, device behavior, or other OSes. The owned harness/target is removed after verification; fixture temp roots self-clean and actual Controller children are reaped. Only the three requested new files remain as deliverables.
