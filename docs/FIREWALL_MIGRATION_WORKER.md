# Firewall Migration Worker

## T03.1 — Snapshot-bound bootstrap metadata

This section documents a native metadata library, **not a running process, wire receiver, body validator or execution supervisor**. `bootstrap.rs` is not added to aggregate modules, commands or the application library in this slice. A bootstrap `running` row means a native attempt was allocated, not that an OS child exists. The parallel private framing/worker contract owns serialization and must be reviewed before a native controller is implemented; no process/pipe/parser code is introduced here.

### Why a separate bootstrap repository

The existing execution job requires a current conversion revision. Source discovery occurs before that revision or inventory exists. Bootstrap jobs therefore reference an actual immutable source snapshot and its exact protected `source_text` artifact directly. They do not invent a revision, inventory, digest or execution-run artifact binding, and do not weaken `start_attempt` or `reserve_run_artifact`.

| Kind | Required input | Native output slot role | Revision dependency |
|---|---|---|---|
| `discover` | Same-project snapshot and its exact finished source artifact | `source_inventory` | None; remains snapshot-bound even if a revision later appears |
| `analyze` | Same source plus a finished same-snapshot `analysis_inputs` artifact | `source_assessment` | Explicit expected parent and exact project revision counter; initial parent `None` plus counter `0` is valid |

Discovery is the minimal discovery/inventory intake, not full assessment with a forced selected context. Output data is immutable and **snapshot-owned**, not attached to an invented execution run. Artifact IDs/slots are minted natively; workers can echo only the expected slot, not choose paths or IDs.

The codec adds exactly three version-1 roles: `source_assessment` and `analysis_inputs` (128 MiB each), and `analysis_frame` (64 KiB, protected frame journaling if needed). `analysis_frame` is not an output/mutation permission. Old roles, wire/AAD encoding, magic and public codec APIs are unchanged. There is no new plaintext storage or generic file-encryption tool.

### Schema and immutable attempt identity

Reserved migration `V0111__firewall_migration_bootstrap.sql` was rechecked for collisions before creation. It adds:

- `fw_migration_bootstrap_attempts`: project/job/attempt/generation, native opaque process token, source snapshot/artifact/hash/length, optional analysis input and explicit parent CAS, native output slot/artifact ID/closed role, local state/version, last accepted worker sequence, result artifact/hash and timestamps.
- `fw_migration_bootstrap_outputs`: the immutable attempt-slot-artifact-role/hash/length/worker-sequence binding committed before publication I/O.

Both tables use same-project foreign-key references and RESTRICT, with immutable identity/binding and retention triggers. Output slot, planned artifact ID and process token are globally unique across attempts. Each retry mints new values. Generation equals attempt in this slice; same-attempt reattachment is not implemented. UUID entropy is acquired before the DB mutex.

Only opaque IDs/tokens, hashes, lengths, roles, counters, states and timestamps are stored. No source/configuration, names, labels, answers, command lines, paths, raw frames, stderr or credential values are persisted in ordinary SQLite. Existing foreign vault envelope IDs retain their exact native contract; no new lexical restriction is applied to them.

### Native APIs and transitions

`Store::new(Arc<Mutex<Connection>>)` requires migrated, FK-enabled native SQLite; callers must keep foreign keys enabled. No migration or startup job is run automatically.

1. `start_bootstrap(&Start)` checks the active project, actual snapshot history, exact same-project source artifact, finished metadata, snapshot ownership/role/version, source hash agreement and matching project key reference. Analyze additionally checks its protected input ownership/role and exact optional-parent/revision counter. It allocates native job/process/slot/artifact identities and returns local state `running`, state version 0, last sequence 0.
2. `admit_output(expected_attempt, &OutputClaim)` compares the latest exact attempt and state version; project/snapshot/job/attempt/generation/process-token echoes; next worker sequence; native slot and closed kind-selected role; and hash/role-size bounds. In **one short transaction**, it reserves the snapshot artifact, inserts the immutable binding and transitions running→publishing. If any binding/CAS step fails, the reservation rolls back too. Native caller I/O starts only after this commit.
3. The native caller receives/validates the real bytes, calls the actual protected artifact `Service::publish`, performs verified `Service::read`/readback and role-specific native body/process/completion checks **outside the bootstrap DB mutex**.
4. `finish_output(expected_attempt, artifact_id, sha256, completed_sequence)` checks the exact current publishing attempt/version, active project, source/input references, analyze parent CAS, exact binding, finished protected artifact metadata/context/hash/length, and next completion sequence before recording a result and transitioning publishing→finished.
5. `stop(expected_attempt, Failed|Cancelled|Interrupted)` is a local CAS that preserves all bindings/artifacts and does not advance wire sequence. `retry(expected_terminal_attempt)` permits only failed/cancelled/interrupted attempts, revalidates their original source/input/parent references and allocates a new immutable attempt and fresh identities. A changed analyze parent needs a new explicit start; retry never silently rebinds old meaning.

CAS state version and worker sequence are independent. The current private exchange's ready 0, output header 1 and completed 2 can be recorded, but there is **no sequence==state-version rule**: a local cancellation after header admission produces version 2 with last worker sequence 1. These methods are not a wire decoder or proof that any ready/completed frame was received. Only typed, process-bound native callers may invoke them.

The artifact reservation logic is shared through a narrow `pub(crate) reserve_artifact_on(&Connection, spec, expected_job)` helper extracted from the actual metadata Store. The ordinary API still owns its transaction and preserves pre-lock validation/error priority. Bootstrap supplies its own transaction for reservation+binding+CAS; it never calls locking Store methods under its DB guard. The helper owns no mutex, transaction lifecycle, crypto or filesystem operation. All original reservation policy and execution-job APIs remain unchanged.

### Failure, cancellation and restart boundaries

| Situation | Metadata/result behavior |
|---|---|
| No revision yet | Discovery and an explicit initial analyze CAS are representable without fake revision IDs |
| Wrong project/source/input role or owner; stale parent; wrong identity/slot/role/sequence/size | Reject before output binding/publication; no mutation role is admitted |
| Slot binding or state CAS fails after reservation | Entire transaction rolls back; no reserved artifact survives alone |
| Cancel/stop wins while publication is in flight | Snapshot artifact publication may finish, but stale version/state prevents accepted result |
| Old process/attempt publishes after retry | Old evidence remains; old token/slot/artifact cannot win the new attempt's result |
| Analyze parent advances during publication | Data can remain finished metadata, but result acceptance fails parent CAS; nothing is erased or rebound |
| Project becomes pending deletion | Starts/retries/new admissions and result acceptance stop; already-started publication can preserve evidence; local stop remains available |
| Restart | Rows/bindings are queryable; nothing is automatically launched, resumed, replayed or deleted |

`get`, `output` and `incomplete(project, after_job_id)` provide metadata reads. Incomplete pages return at most 128 latest running/publishing/interrupted attempts, with an explicit stable job-ID cursor. Interrupted attempts are not automatically retried. Old output bindings remain readable by attempt for reconciliation/audit.

`deletion_blockers(project)` returns active attempt count **and all retained attempt/output-binding counts**. The older execution Store's `request_deletion` can correctly report zero execution jobs while bootstrap jobs exist; that is not erase permission. A future native orchestrator/retirement implementation must account for both repositories and all protected references, including stopped/finished history. There is no deletion, GC or key-reference retirement API here, and no execution uncertainty is cleared.

### Proof limitations and verification

Repository validity is **not** OS-process, blob, body, issuer or UI authority. Finished artifact metadata can be claimed without a real file through the low-level repository; this library cannot prove that its caller ran Service/readback/body checks. That precondition belongs to the future native controller, which must bind the actual owned child/pipe to the opaque token and validate typed frame/body/source/slot/hash relationships before finishing. A matching echoed token is correlation, not OS proof. No bool or result row becomes a transferable approval. Generic source assessment is not target/traffic/compiler/execution admission.

New `bootstrap_test.rs` uses actual V0041/V0110/V0111 SQLite, actual codec/metadata/service leaf shims and synthetic data. Initial compiling-stub behavioral RED was **0/10**, including missing new-role behavior; actual implementation passed **10/10**. An added atomic binding rollback regression brought the final dedicated run to **11/11**. Tests cover discovery without revision, explicit initial/current/stale analyze parents, real same-project role/source checks, generated slots, project/snapshot/process/attempt/sequence/role bounds, transactional reservation rollback, actual Service publication/readback before native finish, cancellation/retry/late data, revision-independent discovery finish, parent-change rejection, pending deletion, retained refs/restart pages, immutable metadata and owned error codes. The real Service fixture keeps its owned files through finish; body checks compare synthetic expected bytes, not an unstaged future assessment schema. Non-Unix fixture branches are metadata-only and not platform storage evidence.

Final offline verification passed **71 tests**: bootstrap 11 plus unchanged prior native 47 and legacy vault 13. The legacy 13 use actual Vault modules with an isolated in-memory actual-schema adapter, not the application migration runner. Clippy with existing project policy and formatting checks passed. Existing AAD vectors and all old tests remain unchanged. No full app build, installs, network/manager/source-vault access, process launch, commits or pushes were performed.

Remaining after this metadata slice: actual transport/receiver integration, real child identity and trusted runtime/environment/descriptor handling, process timeout/cancel/kill/reap, protected diagnostics and typed body admission before result acceptance. Runtime wiring, broader job orchestration, Windows/platform process proof, retirement/GC and crash/resource acceptance are not established by metadata tests.

## T03.2a — Strict private framing and control codec (unwired)

`analysis_protocol.rs` mirrors the separately frozen [private Python protocol](FIREWALL_MIGRATION_ANALYSIS_PROTOCOL.md), not the existing execution protocol. It implements framing/closed control types only: no process, database, artifact publication or body-approval side effect. No aggregate module, app command or runtime wiring is added.

- Header is exactly `FWA1` + ASCII `J`/`B` + unsigned u64 **big-endian** payload length: 13 bytes total. There is no newline/NDJSON fallback or resynchronization scan.
- `read_json_frame`/`write_json_frame` bound J payloads to 65,536 bytes. These are transport-only; the frozen `{}` J golden is deliberately not a valid control.
- Native-selected `BodyRole`/private `BodyLimit` enforce source **268435412**, analysis inputs **134217728**, output **134217728** bytes, with output nonempty. A B header must match the exact previously announced/native-selected length. Marker/phase/length checks happen before allocation/body reads; buffers use fallible reservation. Every read/write request is at most 65,536 bytes and partial transfers are handled.
- Body reads return `Zeroizing<Vec<u8>>`. Bodies remain exact opaque bytes; this module does **not** hash/validate their schema, canonicalize/re-serialize output JSON, decrypt data or issue authority. The eventual controller/caller must verify actual body SHA against output/completion/native references and run required role-specific body admission before publication/result acceptance.
- `ensure_eof` accepts only actual EOF, never a trailing newline, extra frame or other byte. Blocking Read/Write traits themselves supply no wall-clock deadline or process cancellation; the eventual owned-process adapter must supply them.

`encode_control`, `decode_control`, `read_control` and `write_control` implement exactly the ten frozen envelope fields and closed hello/ready/output/completed/error payloads. They reuse the strict firewall ID policy; reject duplicate keys at **every** object depth (including escaped-equivalent keys), unknown/missing properties, invalid UTF-8/JSON, trailing JSON, boolean/float counters, out-of-range counters, unsafe codes and wrong identities/sequences/phases/slots/roles/completion digests. Hello requires the `analysis_inputs` property explicitly even when null; serde Option defaults do not silently make it optional. Discover/analyze pairing, ref sizes/hashes and source/input/output ID distinctions follow the frozen Python contract. Error Display/Debug emit only owned `FW_ANALYSIS_*` codes, never source, I/O or serde diagnostics.

Native `Expected` phase values allow ready0, output1-or-safe-error1, then completed2 as appropriate. No progress, mutation, cancel-stdin, revision/run aliases or arbitrary diagnostic payload is accepted. The codec validates one selected phase at a time; a finite one-shot caller must enforce cumulative frame budget, actual EOF/exit and owned pipe/process provenance. A correctly echoed identity/token remains correlation, not OS-process, UI or semantic authority.

**Wire/local slot mapping:** hello `payload.output_slot.artifact_id` and echoed output `artifact_id` are the native **planned `Attempt.output_artifact_id`**. The separate bootstrap `Attempt.output_slot_id` stays a local immutable binding key, not an extra wire field. A controller first compares the exact echoed planned artifact ID/identity, then constructs OutputClaim using the stored local slot ID. It must never substitute a worker-provided ID or confuse the two.

New `firewall_migration_analysis_protocol_test.rs` produced actual compiling-stub RED **7 failed, 6 safe-rejection cases passed**, then initial GREEN **13/13**. Boundary additions brought author verification to **16/16** with strict Clippy and formatting. Tests pin both literal transport goldens and the 421-byte canonical hello/header; cover all truncations, wrong-phase/magic/type before body access, native phase caps without huge allocations, partial/chunked I/O, exact EOF, valid discover/analyze controls, duplicate/unknown/missing fields, strict scalar/ID/hash/role rules, safe error codes and opaque I/O failures. Main independently passed the **74-test native aggregate** including these 16; no duplicate author aggregate is claimed. These are in-memory codec tests, not a child-process or platform certification.

Next bounded controller work is separately approved as Unix-only intermediate with explicit Windows Unsupported until a reviewed race-safe Job Object slice. Courses' Unix WNOWAIT ownership pattern is not a Windows Job Object implementation. No controller or Windows process code is included in this framing slice.

## T03.2b — Unix one-shot exchange supervisor (unwired)

`controller.rs` is an intermediate **transport/process ownership** library, not native body approval, artifact publication, bootstrap finish or app wiring. It uses std/libc plus existing cached dependencies. No Courses/shared module was changed. The actual Courses private-pipe/above-stdio and WNOWAIT-before-group-signal-before-reap patterns were read before implementation; a Windows solution was not assumed from them.

### Native-only API and exchange

`Controller::new(trusted_python)` accepts an absolute existing executable selected solely by native configuration. **Absolute/executable checks are not binary, ancestor, package or owner attestation.** The caller must attest the interpreter/venv/package and must not expose this constructor/path through IPC, imported data or worker output. The original venv launcher path is retained, not replaced with a canonical framework executable that loses venv isolation. There is no guessed interpreter, install, shell, script/module override or arbitrary argv/environment API.

`begin(identity, Hello, source, optional_inputs, Timeouts, cancel)` validates closed native controls, source/input lengths and actual SHA before spawn. It launches only:

```text
<trusted-python> -I -B -u -m ccie_sidecar.firewall_migration.analysis_worker
```

Environment is cleared with only a fixed `LC_ALL=C` entry supplied. A fresh private empty 0700 directory is the neutral cwd. Only owned private pipe ends are used, explicitly moved above fd2/CLOEXEC to avoid closed-parent-stdio mapping collisions. Startup stderr goes to an owned `/dev/null` sink; no raw startup error/traceback/source is returned. Native embedding must maintain its normal CLOEXEC discipline for other application descriptors; this is not a general sandbox or package-integrity verifier.

Begin sends hello, waits for exact validated ready identity, **then and only then** discloses source/input B frames. It closes stdin after the expected bodies. Source, results and keys are never written to temporary files or placed in argv/environment. No key/vault access occurs here; plaintext is supplied by the already-authorized native caller.

`Session::receive_header()` validates the output/error phase and returns the exact native-slot announcement **without reading its B body**. The caller must persist bootstrap admission/binding before the next method. It must independently compare the wire planned artifact ID before constructing a bootstrap claim with its distinct stored local slot ID.

`Session::read_output()` consumes the session. It reads exactly the bounded announced B bytes, computes actual SHA, validates completed digest, exact EOF and successful leader exit, performs group signal attempt and leader reap, then returns `Received { identity, output, bytes: Zeroizing<Vec<u8>>, group_signal }`. A safe worker error is accepted only as an error exchange with EOF/nonzero exit, never a body result. Wrong identity, digest, truncation, extra byte or nonzero successful-flow exit yields no Received body. Dropping a session, including after failed caller admission, synchronously attempts cleanup/reap. No automatic history, ACK, metadata finish, schema/semantic admission or manager action occurs.

### Deadlines, cancellation and ownership

Startup and overall deadlines use checked Instant math. The one overall wall budget starts before validation/spawn and **does not reset** while the caller persists admission or waits between methods. Private parent pipe ends are nonblocking; Read/Write adapters poll cancellation/deadline at a maximum 25ms wait quantum, including silent peers and blocked input writes. Hashing checks in 64KiB chunks. Once cancellation is observed it remains sticky even if an external flag is cleared. Public blocking methods must be offloaded before any future IPC/UI exposure; no app responsiveness is claimed.

Owned child observation uses `waitid(WNOWAIT)` and never an early `try_wait` reap. The leader PID/PGID is retained until the process-group signal is attempted, then the owned leader is waited/reaped. ECHILD drops signaling authority rather than killing a potentially stale/reused PID/PGID. This relies on exclusive native child ownership; the application must not race an unrelated reaper against this owner. Drop uses synchronous cleanup without requiring an async runtime. Kernel uninterruptible I/O/scheduling can still prevent a hard termination-time guarantee; polling bounds are not such a guarantee.

**GroupSignal is an observation, never universal tree termination proof:**

| Outcome | Meaning / non-meaning |
|---|---|
| `Delivered` | SIGKILL reached eligible group members; not proof that every descendant was eligible, contained or gone |
| `Absent` | Kernel reported no signalable group at that instant; not a general descendant-containment certificate |
| `PermissionUnconfirmed` | Kernel returned EPERM. macOS does this for an exited leader-only group, but live unsignalable descendants are another possible cause; the library does not pretend to distinguish them |

Every successful Received has an actually reaped leader, but none of these variants claims a universally terminated process tree. Same-group descendant signal behavior is tested; privilege-changing/daemon-escaping descendants and a general sandbox are not established. Other group signal/ownership/reap failures yield `Cleanup`, not Received success. Cancellation/drop/errors similarly do not certify all descendants gone. Later native composition must preserve/inspect this evidence and durably retain warnings rather than silently treating PermissionUnconfirmed as cleanup verified. Separate bootstrap cleanup-observation persistence is coordinated independently; this module does not write it.

### Verification and remaining scope

New `firewall_migration_controller_test.rs` had compiling-stub behavioral RED **11 failed, 1 owned-error case passed**. A real macOS probe additionally reproduced zombie-leader group EPERM; leader exit alone was deliberately **not** used as proof of no live members. Final author verification passed **17/17**, strict Clippy and formatting. Tests cover source-before-ready prevention, fixed argv/environment/private stdio/cwd/PGID, pre-spawn hashes/config/deadlines, header/admission/body split, malformed/replayed identity, actual SHA/truncation/extra/nonzero rejection, safe errors, startup/body/exit/admission-gap deadlines, blocked B writes, sticky cancellation, Drop, actual leader reap, WNOWAIT reservation, ECHILD and same-group descendant signals plus explicit ambiguous evidence.

Two tests use the actual preinstalled isolated worker after coordinator refreeze: successful private discovery and safe invalid-source rejection. The other trusted static fake peers exercise transport/lifecycle adversaries, not runtime/package certification. They write only PID/environment/stdio boolean metadata, never received source/results. PID metadata is published atomically so an intentional timeout/kill cannot expose a truncated PID file. Lifecycle tests also have an independent host suite timeout, and fake peers self-limit independently of controller timers. macOS/Python may synthesize nonsecret locale variables; the fixture distinguishes these from inherited application environment. No real application DB, OS keychain, imported source or manager is used.

This intermediate controller is **Unix-only**. Non-Unix constructors/methods return owned `Unsupported`; no unsafe std-path process fallback exists. Windows requires separate reviewed race-safe Job Object assignment before child execution, kill-on-close/handle lifetime and pipe-inheritance work. No all-OS, process-containment, hard-kernel-deadline, runtime packaging, semantic-body, RSS/performance or full T03 completion claim is made.
