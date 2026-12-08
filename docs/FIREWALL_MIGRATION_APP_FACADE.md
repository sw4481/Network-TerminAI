# Native application facade

## Exposure is deliberately separate

The new files do **not** register a module, command, managed state, menu, frontend mount, navigation guard, or capability. The coordinator must complete native main-window navigation locking, configured-origin policy selection, independent SDK frame-origin/ACL review, response review, and actual application compilation **before exposure**.

`commands::firewall_migration::ManagedState::new(policy, attested_python)` is separate Tauri managed state. It lazily constructs `facade::Core` using the existing `AppState.db` and the exact existing `AppState.vault.lock` Arcs. No new connection, VaultLock, root-key copy/cache, generic bridge, agent, RAG, event stream, or telemetry is introduced.

Capabilities advertise `supported` only when both the platform is Unix and a native package attestation is present. The same pure readiness predicate guards `choose_import` before accessing AppState/vault metadata or displaying the OS chooser; an unattested package cannot offer a chooser and then fail later during lazy core construction.

`Some(python)` is an explicit **native package trust precondition**: the integrator must attest the executable, venv/package and ancestor ownership. The adapter additionally requires exact equality with `commands::sidecar_spawn_target().0`, preserving its venv launcher. Path equality and `Controller::new` executable checks do not themselves establish package trust. `None` disables core/file/worker operations without trying a different interpreter. No cwd or imported/renderer path determines the interpreter.

Core derives its canonical native profile from the actual SQLite `Connection.path()`, retains the corresponding companion lease, and create-only provisions `db_parent/firewall-migration` with mode 0700. The encrypted files store lives in its `artifacts` child, so the existing database parent need not be chmodded or already private. Existing roots are validated, not chmodded. Existing files-store validation also checks private immediate-parent/root ownership and platform ACL requirements. Foreign-key/migration preconditions remain the existing stores' responsibility. Unsupported platforms reject before feature file/key/process effects.

Application/profile shutdown must call `ManagedState::shutdown()`. It requests Runtime shutdown and helper cancellation without claiming a deadline or process-tree cleanup. Core drop is an additional cancellation backstop. Tab close must not shut down the managed core. Constructor/reopen/list/status never adopt or automatically execute persisted work.

## RAW request and sealed response

Command name: `firewall_migration_call`. Tauri receives `ipc::Request`, not a typed renderer payload parameter. Its JSON body is the root object:

```json
{"version":1,"requestId":"000102030405060708090a0b0c0d0e0f","replyKey":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"operation":"capabilities","payload":{}}
```

Caller policy is checked against native window label and URL before any native side effect. SDK frame-origin/ACL enforcement is an independent prerequisite; a top-level URL check is not presented as iframe authority. Admission accepts only the fixed operation union and exact root/payload keys, checks bounded JSON depth/node/byte budgets and actual JSON-encoded length (1 MiB), then validates reply key and binding before cloning payload data. This bounds **broker admission of SDK-preparsed JSON**, not SDK pre-parser memory. The SDK has already handled duplicate JSON object keys.

After admission, success and business errors pass through existing `ResponseKey::parse`, `ResponseBinding::new`, and `seal_reply`. Decrypted JSON is exactly one of:

```json
{"version":1,"operation":"cancel","requestId":"000102030405060708090a0b0c0d0e0f","ok":true,"data":null}
```

```json
{"version":1,"operation":"review","requestId":"000102030405060708090a0b0c0d0e0f","ok":false,"error":{"code":"FW_MIGRATION_PREVIEW_UNAVAILABLE"}}
```

Every success owns its `data` property, including null for an empty result. Business error codes are fixed `FW_MIGRATION_*` literals; no source-derived exception text is reflected. Admission failures alone reject with a fixed source-free code. A catastrophic task/crypto/outer-serialization failure rejects with JSON null, never plaintext business data or exception text. There is no plaintext fallback. Nothing logs/emits/traces request bodies, keys, passphrases, source paths, helper results, or decrypted replies.

Public projections are bounded by the existing helper's 2 MiB output cap; the final JSON writer enforces the response codec's 4 MiB plaintext cap. Oversize public output becomes a sealed `FW_MIGRATION_PREVIEW_UNAVAILABLE`, never truncated. Private source/assessment/input/helper buffers are limited to 16 MiB before protected read/allocation; private PrepareInitialInputs/EncodeCandidate outputs never go to the renderer. Intake separately retains its existing 268435412-byte source ceiling and may return a valid receipt even when later review/start exceeds the smaller helper ceiling.

## Frozen operations

| Operation | Payload | Success data |
|---|---|---|
| `capabilities` | `{}` | `{supported,platform,sourceAssessmentOnly:true,targetWritesEnabled:false}` |
| `vaults` | `{}` | `{vaults:[{id,name,unlocked}]}` from existing native store/shared lock |
| `create_vault` | `{name,passphrase}` | Fixed sealed `FW_MIGRATION_USE_VAULT_SETTINGS` error |
| `unlock` | `{name,passphrase}` | Fixed sealed `FW_MIGRATION_USE_VAULT_SETTINGS` error |
| `choose_import` | `{envelopeId}` | `{dismissed:true}` or `{dismissed:false,projectId,snapshotId,sourceSha256,sourceByteLength}` |
| `list_projects` | `{}` | `{projects:[{projectId,snapshotId,sourceSha256,sourceByteLength,envelopeId,lastJob?:identity}]}` |
| `start` | `{projectId,snapshotId,kind,context?,bindUnwrapped?,selected?}` | `{identity}` |
| `status` | `{identity}` | `{identity,state,owned,cancellationRequested,resultAvailable,vaultUnlocked}` |
| `cancel` | `{identity}` | `{identity,cancellationRequested}`; not-owned means false |
| `review` | `{identity}` | `{kind:'discovery'|'assessment',view:helperJSON}` |
| `reassess` | `{identity,baselineBinding,selected? ,answerProposals?}` | `{identity}` |

`identity = {projectId,jobId,attempt,generation}`. States are `running|publishing|finished|failed|interrupted|cancelled`; cancellation requested is never reported as a persisted cancelled transition. No process token is returned.

Lock-state checks use existing `VaultLock::is_unlocked`, not `with_key`: polling must neither borrow key material nor extend the shared idle-unlock timestamp. Actual Service/Intake key-use semantics are unchanged.

The coordinator chose existing Vault Settings for create/unlock. Existing VaultStore create/unlock APIs span KDF/keyring work with `&Connection`; this facade does not introduce a new database-guard/keywork exception or a second connection to reuse them. Unsupported-operation payloads are not cloned into native work. Existing Vault Settings APIs are unchanged and outside this facade. The user unlocks there, then refreshes vaults.

`choose_import` uses only the OS file chooser and existing `SelectedSource` native grant. No JS path endpoint exists. It checks the exact native envelope/shared unlocked state before the dialog, then rechecks native window/origin and shared unlocked state after selection. Dismissal creates no core/files/project rows. Import receipt is independent of discovery and triggers no automatic job. No filename-derived project name is persisted; the underlying metadata has no project-name/source-path field.

`list_projects` reads only bounded native metadata (maximum 256 rows; otherwise explicit unavailable preview error), joined to active projects and finished owned source snapshots/artifacts. It never opens a source blob or reads labels/paths. Optional lastJob is observational metadata, not runtime ownership.

## Native execution and review

Core resolves source ownership from actual snapshot history, artifact role/state, project/envelope/key-version identity and immutable digest/length. Service verifies protected bytes. Discover calls Runtime start once with no inputs. Analyze calls actual FWR1 `PrepareInitialInputs` with the protected source and explicit context/selection/binding arguments. The helper owns typed component decisions and excluded-feature complement. Native root/binding verification occurs before publishing a new UUID `analysis_inputs` artifact owned by the same snapshot; a Service readback verifies it before the single Runtime start. Native code does not duplicate `canonical_source_answer` or hand-build canonical component decisions.

Context is `{kind:'global'}` or `{kind:'vdom',vdom}` on the wire; native helper args normalize global to `{kind:'global',vdom:null}`. An absent feature selection means all eight fixed features; otherwise native validates membership/uniqueness and passes canonical feature order. Fully unwrapped sources require explicit binding; no filename/header scope inference is performed.

Review resolves the exact finished attempt and its original snapshot/source/input/output references, digests, output slot, role, envelope/key version and protected bytes. Discover runs actual `Discovery` with source+discovery buffers; Analyze runs `Assessment` with assessment+inputs. Only helper-minimized discovery/assessment/questions/requirements views cross the sealed response. Source/config/canonical inputs/keys never do. Helper group-signal evidence is not process-tree-gone proof.

One facade mutation gate covers baseline check through helper/publication/start. Runtime capacity is checked before a helper/publication, including locally owned terminal-but-not-yet-reaped tasks and persisted active metadata. Genuinely owned live work returns `FW_MIGRATION_BUSY`. A persisted Running/Publishing row without a matching owned runtime task returns **`FW_MIGRATION_RECONCILIATION_REQUIRED`**. This is an explicit capacity limitation/error-guidance distinction, not recovery: the facade preserves every old attempt/token/history/artifact row, never calls stop on an unowned row, and does not replay, adopt, restart or signal unknown processes. An exclusive lease or absent runtime handle is not proof an old child stopped. Broader reconciliation requires a separately approved policy.

Canonical friendly UI wording: “A previous migration attempt requires reconciliation. Its worker or cleanup state is unknown. Starting another job is disabled; no previous work was stopped or restarted.”

Reassessment requires exact current project attempt identity, finished assessment and the exact helper questions binding `{sourceSha256,contextKey,assessmentDigest}`. It never substitutes a newer attempt for the submitted baseline. Both scope and answer changes together, or neither, are rejected.

- Scope change calls PrepareInitialInputs using context/unscoped-binding evidence from the protected baseline inputs, not new renderer context. **It intentionally drops prior operator answers and creates a new interview requiring re-review.** The UI must communicate that; old immutable inputs remain unchanged.
- Answer change passes source+assessment+inputs+renderer proposal JSON to actual `EncodeCandidate`; the existing helper retains binding/stale/null/canonical-category guards. The frontend must submit its folded current parent-map proposals, not only its last edit.

Only complete helper output that passes native binding checks is published. Helper failure/stale baseline does not create a new input/job. Subsequent storage/start failure retains evidence rather than deleting/forging/repairing a publication. There is no automatic deployment or target operation.

## Verification boundaries

New synthetic-only leaf tests compile the real facade, crypto, stores, Service, Intake, Runtime, Controller and FWR1 worker. They exercise admission/escaped-byte limits, encryption/null data, explicit-global source preparation/analyze/review, discovery, scope reassessment, actual candidate encoding/null rejection, stale attempts, wrong-vault lock state, busy capacity, cancellation generation, native dismissal/import/oversize selection, and persisted restart without adoption. No real profile, vault, keychain, source config or target was read.

The isolated leaf harness uses the new integration-test source as its `[lib]` target and must be run with `cargo test --offline --locked --manifest-path <isolated-manifest> --lib`. Omitting `--lib` also attempts a normal non-test library build, where the existing codec's intentionally `cfg(test)`-only `test_aad` helper is unavailable; that harness setup failure is not a production/runtime RED and does not justify changing production/helper cfg. Final narrow-review cohort: 24 tests (22 new facade tests and two inherited worker wire tests), including actual RED→GREEN readiness and reconciliation-guidance regressions.

The native Tauri adapter cannot be type-checked by the pure leaf crate. Its formatting/parser check is not claimed as application compilation or GUI/native chooser verification. Main integration must compile the actual Tauri app and verify caller/nav/ACL/response conditions before registration.

An upstream integration RED was reported to the helper owner: actual PrepareInitialInputs with an unwrapped address source and bindUnwrapped=true initially produced inputs rejected by actual analysis_worker._analysis/assessment_v3._guard. The helper owner fixed inapplicable component binding buckets without weakening the frozen validators. The exact original unwrapped global fixture now passes this facade's prepare/analyze/review/scope-reassessment roundtrip; the candidate test also passes both wrapped and fully unwrapped explicit-bound VDOM identity sources through actual EncodeCandidate. No facade-side input rewrite/source wrapping/schema bypass was introduced.
