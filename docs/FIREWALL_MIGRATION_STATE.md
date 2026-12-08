# Firewall Migration Metadata and Checkpoints

T02.3a is a native SQLite metadata repository only. It is not full T02, file/DB orchestration, a supervisor, an approval issuer or execution authority. `store.rs` is deliberately **not added to the feature module or runtime wiring** in this slice. Migration V0110 was reserved by the coordinator and rechecked for collisions immediately before creation.

## Schema and privacy

`V0110__firewall_migration.sql` adds six tables:

| Table | Bounded ordinary metadata |
|---|---|
| `fw_migration_projects` | Opaque project ID, exact existing `vault_envelopes.id`, declared key version, active/pending-delete state, current immutable revision reference and CAS counter, creation time |
| `fw_migration_owners` | Globally unique opaque owner ID, same-project ownership, closed snapshot/revision/run kind, creation time |
| `fw_migration_artifacts` | Opaque artifact/owner/project IDs, closed codec role/version, pinned envelope/key-version reference, plaintext hash/length, optional ciphertext descriptor, publication state, run attempt/generation when applicable, creation time |
| `fw_migration_history` | Immutable snapshot/revision/manifest/approval protected-artifact references, content/subject hashes, same-project subject and parent references, closed action, creation time |
| `fw_migration_jobs` | Immutable run-attempt identity and revision, bounded generation/sequence, local checkpoint state, creation time |
| `fw_migration_checkpoints` | Immutable attempt/generation/sequence-bound protected worker-message artifact reference, local state, creation time |

There are no source/configuration bodies, names/labels, hostnames, answers, target details, credential material, free-form diagnostics or arbitrary JSON columns. Protected bodies stay in encrypted artifacts. Callers must supply genuinely opaque IDs, not encode sensitive labels into syntactically valid IDs. Firewall-owned ID validation (project, owner, artifact, history and run/checkpoint identities) reuses the coordinator-owned `artifact::validate_id`: 1–128 ASCII letters/digits/underscore/hyphen, no dots. Hashes are exactly 64 lowercase hex bytes. Role/version/size validation reuses actual `Context::new` and storage `checked_envelope_len` before acquiring the DB mutex, rather than copying their policy.

**Foreign native vault envelope IDs are not firewall-owned IDs.** Actual V0041 defines `vault_envelopes.id` as unrestricted TEXT; this repository preserves that existing exact foreign-key/lookup contract without trimming, case folding, substitution, an invented alphabet or a new lexical length cap. Existing dotted/colon/Unicode/space/empty/long/quoted TEXT identifiers remain exact native references, not a new source-data or authority namespace. Creation still requires the actual existing FK; artifact reservations must exactly match the project's pinned native envelope reference. Unknown foreign IDs fail project creation through the real FK, while reference-count reads of unknown exact values return zero. All values remain parameterized; foreign-ID failures still use owned error codes.

Composite foreign keys bind artifacts, owners, history, attempts and checkpoints to the same project. Projects pin the exact envelope plus a positive bounded key-version reference; artifacts must match that project reference. Key versions are metadata declarations here, not proof that a corresponding native key generation exists. No active-vault fallback occurs. FK relationships use RESTRICT, never cascade. Update/delete triggers protect immutable identities/history/checkpoints and constrain publication/job transitions. This slice intentionally supplies no history-retirement or physical deletion API.

`Store` follows the existing `Arc<parking_lot::Mutex<rusqlite::Connection>>` pattern and requires a migrated foreign-key-enabled native connection. `new` rejects foreign keys disabled at construction; native connection owners must keep that setting enabled afterward. Dynamic values are parameterized. Transactions cover only short metadata comparisons/inserts/updates. No crypto, file I/O, network or external key operation runs under this repository's DB mutex. Public errors use only owned `FW_STATE_*` Display/Debug codes, without raw SQL errors or supplied values.

## APIs and safe points

- `create_project`, `project`, `reserve_owner`: establish/read immutable project/key identity and typed native owner reservations; no labels or plaintext data.
- `reserve_artifact`: reserve non-run metadata before publishing a blob. `reserve_run_artifact(expected_job, spec)` additionally compares the exact latest native job snapshot and persists its attempt/generation, preventing automatic rebinding to a retry. Run artifacts cannot be reserved through the unscoped method.
- `mark_published`: atomically record a ciphertext descriptor only from `reserved`, with the exact reserved plaintext length plus 44 and bounded ciphertext hash/length.
- `finish_publication`: compare the expected ciphertext hash and move only `published` to `finished`.
- `artifact`, `incomplete_publications(project, after_id)`: retrieve metadata/recovery pages. Pages are at most 128 entries with an explicit stable-ID cursor; partial publication is retained for later reconciliation, not silently deleted or treated as complete.

**All three publication states are metadata, not filesystem evidence.** The tests can complete them without creating a blob, deliberately demonstrating this limit. The future native service must encrypt/publish/verify the actual owned blob outside the DB mutex, compare exact hashes/length/context/key identity and then call the corresponding metadata safe point. A supplied descriptor or a `finished` database row cannot establish file existence/authenticity by itself. No startup recovery task is scheduled here.

## Immutable history and revision CAS

`record_snapshot` references a finished metadata artifact of role `source_text`, owned by that same snapshot. `append_revision` references a finished `conversion_revision` artifact owned by the new revision and an existing same-project snapshot. It compares the expected project revision counter, inserts immutable history and advances the project pointer in one transaction; a stale counter does not insert a new history row. Parent history remains immutable.

`record_manifest` references a protected `execution_manifest` artifact owned by the current conversion revision. `record_approval_reference` stores a protected historical reference, binding the stored subject digest and one closed action: conversion subjects permit only `review_conversion`/`conversion_review`; manifest subjects permit only a single stage/prepare-target/assign/deploy/cleanup action and an `execution_approval` artifact. Both require the current revision; old historical references remain readable after later revisions.

**These are reference-shape/ownership checks, not trusted approval issuance or proof of matching protected document semantics.** No approval flags or reusable permission tokens are produced. Actual issuer/user interaction, exact canonical body hashes, embedded conversion/manifest/target/action semantics, blob verification, authority freshness and later execution admission remain separate native responsibilities. A caller cannot turn ordinary stored data into trusted approval by calling this repository.

## Attempts, checkpoints and deletion intent

`start_attempt(project, run, revision, expected_previous_attempt)` binds the current immutable revision. The first attempt expects zero; retries require the exact latest terminal finished/cancelled attempt and retain the same run/revision. Counters/generations/sequences are bounded by 2,147,483,647. For this slice generation equals attempt: same-attempt process reattachment is not implemented.

`checkpoint(expected_job, artifact, next_state)` compares the exact current attempt/generation/revision/sequence/state, requires a finished protected `worker_message` artifact reserved for that same attempt/generation, then atomically inserts an immutable checkpoint and advances the sequence. Each checkpoint artifact can be consumed only once. Stale handles, old-attempt artifacts under a new handle, generation mismatches and duplicate receipt artifacts reject without advancing the job.

Local states are running, uncertain, finished, cancelled. **Uncertainty is sticky**: additional uncertain evidence may be retained, but it cannot be cleared by cancellation, completion, restart or blind retry. A future reviewed reconciliation operation is required before any such transition is supported. Even finished/cancelled rows are local metadata claims, not evidence of verified manager completion/rollback.

`job`, `checkpoints` and `incomplete_jobs(project, after_run_id)` return bounded recovery data only. Checkpoint pages have a sequence cursor; incomplete-job pages have a stable run-ID cursor, each capped at 128. Actual SQLite backup/close/reopen tests verify that rows survive repository reconstruction without automatic scheduling or resumption.

`request_deletion` records pending deletion and returns active/uncertain job and incomplete-publication counts. It deletes nothing and releases no envelope references. New owners, revisions, ordinary artifact reservations and new attempts stop. Existing artifact publication can finish; narrowly scoped late `worker_message` artifacts for the exact existing running/uncertain attempt can still be reserved/published/checkpointed so deletion intent cannot discard receipts. A zero blocker count is not authorization to erase history. No GC, filesystem scan, orphan deletion or manager cleanup is performed.

## Mandatory key guard before exposure

`envelope_references(envelope_id)` counts **all** project references, including pending deletion, even if no blob has yet been recorded. Reference retirement/deletion is deliberately unavailable here. The free `envelope_reference_count(&Connection, envelope_id)` supplies the same query to native guards that already hold the connection, avoiding recursive mutex locking; query errors must not be interpreted as zero. This is a count at a moment in time, not an atomic cross-service key-deletion capability.

### T02.3b: SQL-first envelope deletion guard

The prior `vault/envelope.rs::delete_envelope` deleted keyring entries before attempting SQL DELETE; a migration-project FK rejection arrived too late. This specific path is now fixed, without changing the public signature or adding migration-specific lookup/namespace rules:

1. Require an autocommit connection with foreign keys enabled. Otherwise return an existing `VaultError::InvalidInput` with a fixed nonsensitive message before mutation. Rejecting an outer transaction prevents later rollback from restoring live metadata after external key deletion. The actual command caller already holds the application's DB mutex, not an outer SQL transaction; production `db.rs` initializes FK ON.
2. Cache the secret keyring references, then drop the SELECT statement.
3. Execute `DELETE FROM vault_envelopes WHERE id=?1` in SQLite autocommit. Its FK decision and commit happen **before any keyring call**. An active or pending-delete migration project, or any injected SQL failure, leaves all cached keyring entries untouched. A concurrent reference insert either wins before deletion and blocks it, or runs after committed deletion and fails its own FK; an advisory reference-count snapshot is not used as permission.
4. Only after SQL succeeds, attempt the existing best-effort cleanup of cached keyring entries. Missing/backend-failed cleanup remains tolerated as before; successful SQL deletion is not rolled back after an external cleanup failure.

No explicit SQLite writer transaction is held across keyring callbacks. This matters because actual `DbKeyringStore` owns its own connection/mutex and writes separately. The method uses only its borrowed connection and does not reacquire the application's DB mutex or call the locking repository count method. Foreign envelope IDs remain exact parameterized native references; no firewall-owned ID syntax is imposed. Legacy databases without the firewall tables still use their existing cascades and cleanup.

New `firewall_migration_vault_guard_test.rs` compiles the actual Vault modules and uses only synthetic schemas/data and an in-memory SpyKeyring. Genuine behavioral RED was **2 passed, 6 failed**: active/pending FK rejection and injected SQL failure still called `keyring.delete`; a peer connection observed the envelope and secrets still present during cleanup; FK-disabled and outer-writer-transaction inputs were not rejected. GREEN is **8/8**, including unchanged best-effort cleanup semantics. A separate connection to the same uniquely named in-memory SQLite database observes zero envelope/secret rows and can write during cleanup while the simulated command caller holds its application mutex. No real OS keychain or application database is accessed.

Combined offline verification passed **49 tests**: prior native migration 28, new deletion guard 8, and all 13 unchanged legacy `vault_envelope_test.rs` tests. Those 13 use actual Vault implementation source with a temporary in-memory fixture applying the actual V0041/V0045/V0046/V0110 SQL, **not the production application migration runner**. Formatting checks pass; Clippy passes with the existing production lint policy (including its existing wide-interface allowance), with no production Cargo/lint changes.

**Remaining lifecycle boundary:** this fixes envelope deletion ordering only. Replacement/rekey and other destructive key operations still need appropriate reference/lifecycle checks before exposure. File/state/key orchestration remains unwired. A crash or backend failure after SQL commit can leave unreferenced encrypted keyring entries; no durable cleanup queue, automatic GC/retry, rekey framework, crash-atomic external cleanup or secure-erase promise is implemented. The metadata repository itself still touches no key material.

## T02.3c: native protected-artifact service (unwired)

`service::Service::new(metadata_store, files_store, Arc<VaultLock>)` composes already-validated native components. The trusted private root is selected when constructing the files store, not through a service request. The service has no caller path, master-key argument, key cache, auto-unlock, network/manager API or active-vault fallback. Only the existing native root-key generation **1** is supported; higher declared project key versions fail before artifact reservation rather than guessing key material.

### Native-only APIs

- `publish(&Publication, plaintext, expected_job, cancel)` accepts a native intent containing only project/artifact IDs, an existing typed owner ID/kind and closed codec role/version. Envelope/key version come from the native project row; plaintext length and SHA-256 are computed natively over exact supplied bytes. Metadata is reserved before file publication, using actual `reserve_artifact` or `reserve_run_artifact`. Owners are never implicitly minted. The reserved row is reloaded and its native project/owner/role/key binding determines all file/AAD I/O. Existing rows must match the exact request and body hash/length.
- `read(project_id, artifact_id, cancel)` requires finished metadata, then verifies the actual ciphertext descriptor/hash/length, authenticated native context/key/header and plaintext hash/length before returning `Zeroizing<Vec<u8>>`. Historical run-artifact reads are protected evidence reads, not current-attempt admission. A finished row alone is never proof.
- `recover_known(project_id, artifact_id, expected_job, cancel)` verifies a known published/finished descriptor and actual protected bytes, then finishes metadata if needed. It does not publish a new blob, scan/adopt unknown files, resume a job, issue an ACK or replay a server operation. Known missing/corrupted blobs fail closed even if the original input bytes are supplied again through `publish`.

A run owner requires the exact current native `Job` snapshot and matching reserved attempt/generation; a non-run owner rejects an unexpected job argument rather than ignoring it. Native project/owner/role/hash identity cannot be silently rebound on retry. Pending deletion blocks new regular publication; only an exact existing running/uncertain run's `worker_message` late evidence can use the repository's permitted reservation path. Explicit recovery of an already-known descriptor can finish existing evidence without creating a new blob. Publication does not advance checkpoints or insert history/approvals.

**This native Publication API is not user/worker authority.** Future commands/supervisors must bind session/project/expected artifact slots before constructing it; worker-proposed arbitrary context is not permission. Role/version/caps and exact-byte hashing are enforced, but JSON/control-frame/body semantics, canonical-byte production, issuer/target/approval authority and execution admission are **not** performed by this publisher. T03/T12 callers must validate those boundaries. Generic protected bytes are not promoted into an approved document or trusted receipt merely because publication succeeds.

### Key and cancellation boundary

All DB calls return owned metadata before `VaultLock::with_key` begins. Its closure uses only the borrowed native key for bounded existing file/AEAD operations and native readback hashing; no DB mutex, network call or nested vault access occurs inside. The key is not copied or retained outside that callback. The key mutex is released before metadata descriptor/finish writes. Locked/expired expected envelopes fail with owned `FW_SERVICE_*` codes; another unlocked envelope is never substituted.

Cancellation is a cooperative borrowed `AtomicBool`, checked before reservation, key/file access and finishing/returning data. An already-started bounded file/crypto callback may complete; after successful readback the service records its owned ciphertext descriptor even if cancellation raced the I/O, then can stop before finish. No encrypted evidence is deleted as rollback. Locking/expiry stops new key access, not retroactive erasure of an in-progress callback or plaintext already returned to a native caller. The existing key mutex may remain held for bounded synchronous file/crypto work; there is no invented key lease, clock/AAD cache or RSS/performance guarantee.

### State/failure matrix

| Point | Retained state and permitted recovery |
|---|---|
| Invalid binding/size/version, unexpected/stale job, pre-cancel or reserve failure | No new file; no new metadata when reservation did not happen. Existing evidence is not altered. |
| Reserved metadata, then locked/expired/cancelled before file access | Reserved row remains; unlock plus the original exact matching bytes is required to publish. |
| File published/read back but descriptor DB write fails, or job freshness changes before recording | Reserved row without descriptor plus a possible encrypted orphan. Explicit matching-byte retry can create a fresh nonce/blob; it never scans, adopts or deletes the unknown prior file. |
| Descriptor recorded, then finish fails or cancellation stops finish | Published row retains its exact known descriptor. Explicit `recover_known` reopens/authenticates/hashes it before finishing. |
| Known descriptor missing, corrupt, wrong-context/key or wrong plaintext hash/length | Fail with owned error; do not overwrite, silently regenerate, trust the row or return plaintext. |
| Finished metadata / repeated matching request | Reopen and verify actual native-bound bytes before idempotent success; no blind metadata-only fast path. |

The filesystem-before-descriptor window is real. There is no cross-filesystem/SQLite transaction, rollback deletion, orphan GC, arbitrary adoption or crash-atomic publication claim. Native reservations/current-job checks protect metadata transitions; they are not a cross-component lifecycle lease. In-flight evidence may complete while deletion/locking/cancellation is being requested, but no manager action is issued here.

### Service verification

New `firewall_migration_service_test.rs` uses leaf shims of the actual metadata/files/AEAD/VaultLock sources, actual V0041/V0110 synthetic schemas and uniquely owned private temporary directories. A compiling nonfunctional stub produced genuine behavioral RED **0/11**, then actual composition passed **11/11**. This demonstrates missing service behavior, not a claimed bug in a previously implemented service. Tests cover native ciphertext-only roundtrip/idempotency, lock/expiry/no fallback, unsupported generation, existing typed owners, unexpected/stale jobs, conflicting body/context/project, known-descriptor recovery, both DB publication failure windows, retained orphans, cancellation/reservation failures, missing/corrupt/wrong-context/key/plain-hash rejection, pending-delete late evidence without ACK/history, role bounds and explicit lack of semantic-body authority. No plaintext temporary file is introduced. Final combined offline verification passed **60 tests**: service 11 plus prior 49 (native migration 28, deletion guard 8, unchanged legacy vault 13 with the in-memory schema-adapter caveat above). All test sources run as normal integration targets with actual implementation leaf shims. Clippy with existing project lint policy and formatting checks passed; production code was held stable for coordinator review, apart from one notified whitespace-only rustfmt correction.

## Verification and scope

New `firewall_migration_store_test.rs` includes real AEAD/codec/files/store shims and applies actual V0041 vault schema plus V0110 to synthetic SQLite databases. Initial RED was an honest missing-store compile failure before implementation, not a claimed behavioral defect. Tests cover FK enforcement/envelope pinning, project/owner/key isolation, publication safe points and immutability, revision CAS/history/action references, stale attempts/generation/old-result artifacts, unique receipt consumption and rollback, sticky uncertainty, late receipts after deferred deletion, key reference retention, bounded recovery paging, actual SQLite reopen, hash/ID/size/counter limits without huge buffers, metadata privacy and owned errors. No real application database or keyring is used.

Final verification passed **9 metadata tests**, plus the unchanged **4 codec** and **9 filesystem** tests, with metadata and filesystem sources used as normal integration-test targets. Strict isolated Clippy (`--all-targets -- -D warnings`) and rustfmt checks passed. The borrowed-connection guard seam also had a missing-function compile RED before extraction; neither compile RED is represented as proof of a prior runtime bug.

A subsequent native-ID compatibility review added only `firewall_migration_state_review_regression_test.rs`, leaving the original nine metadata tests unchanged. Actual behavioral RED was 0/3: an existing `site.prod` V0041 envelope was rejected as `FW_STATE_INPUT`, and unknown foreign values were lexically rejected before reaching their real FK. Removing only the three misplaced firewall-ID validator calls produced GREEN 3/3 while preserving strict firewall-owned IDs. The regressions also cover exact case/whitespace distinctions, legacy Unicode/colon/empty/long/quoted identifiers, artifact envelope matching, parameterized lookups and counts retaining pending-delete projects. Full review verification passed **28 native tests**: codec 4, canonical byte handoff 1, filesystem 9, strict firewall identifiers 2, unchanged metadata 9 and new foreign-ID regressions 3; strict Clippy and formatting passed.

Verification uses Rust 1.97.0 and a unique offline Cargo harness with root-locked cached dependencies, including rusqlite 0.32.1 (`bundled`, `backup`, `limits`) and parking_lot 0.12.5. No production Cargo or library/module wiring changes, full Tauri build, installs, network, commits or manager operations. The isolated build target is inspected and removed after verification; small evidence is retained separately.

Still pending: runtime wiring and broader file/key/service orchestration, other destructive vault lifecycle guards, semantic protected-body/issuer verification, native authority/admission, worker supervision and reconciliation, ownership-aware artifact/history retirement/GC, Windows storage, and OS/crash/performance acceptance. This repository does not claim full T02, working runtime restore or safe execution approval.
