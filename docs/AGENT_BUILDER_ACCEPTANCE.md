# Agent Builder acceptance evidence

Date: 2026-12-13

## Verdict and evidence scope

**The native Builder lifecycle was exercised successfully in the actual Tauri application against two controlled HTTPS services.** This is not a claim that every repository-wide check is green. Final regression results and unrelated working-branch blockers are distinguished below.

The run used an isolated temporary HOME, a unique acceptance application identifier, a nonpersistent native WebView, synthetic credentials, and per-origin fixture CA trust. The normal application profile and browser-control credentials were not used. The native image was pinned by SHA-256 (`126cbe655f70e5d56aa04df3b6345b704e9ffd9e0e29d4a13623e00a93b244c2`); subsequent native edits were lint/test-only. Frontend and Python code came from the source checkout for that run. The later connection-hint-only correction has separate mounted-component, full frontend, TypeScript and build evidence; it does not change execution behavior.

The provider was the **deterministic local OpenAI-compatible protocol fixture**, not a genuine language model. The app's configured-provider/NDJSON/native HTTP paths were real; model quality, arbitrary-document understanding, and real hardware were not evaluated by this run. Synthetic-IPC component tests and fixture self-checks are separate evidence, not substitutes for the native run.

## Actual native lifecycle

| Check | Observed result |
|---|---|
| Conversational creation | Generated from the service's exported OpenAPI through the real Settings form. All eight documented operations remained in the inventory. Generation was inactive/unconfigured and sent no product requests. No per-service app rebuild was needed. |
| Honest gaps | The first fixture export used unsupported schema constraints. The UI retained all eight operations and identified three as non-executable. A native regression reproduced this before the fixture was corrected to supported contracts; native validators were not loosened. |
| Separate credentials and safe activation | Entered credentials only in the connection form, selected an unlocked synthetic vault and explicit CA trust, reviewed non-mutating operations, selected the safe health test, then saved, tested, and explicitly activated revision 3. Architect access remained off by default. |
| Standalone read | Authenticated `GET /widgets` reached target A and returned its actual state. |
| Denied write | Denied an exact `PATCH /widgets/1`; the service observed **zero PATCH requests**, zero receipts, and unchanged state. |
| Approved exact write | A fresh native preview bound destination, body and hash. Approval produced exactly one observed PATCH and receipt 1, changing `before` to `after`. The remote body hash matched the preview. |
| Explicit reversion | A separate preview/approval restored `before`, producing receipt 2. No automatic rollback was claimed. |
| Form encoding | Approved the exact URL-encoded request. The strict service validated its media/field/value and recorded receipt 3 with the same serialized-body hash. |
| Architect opt-in | Enabled explicitly after activation. Actual direct and delegated reads reached the native broker and service. |
| Architect approvals | Delegated denial left the PATCH count and receipt unchanged. Approved direct and delegated writes produced receipts 4 and 5. Separately approved delegated reversion restored `before` with receipt 6. |
| Stale opt-out | Held a real model request, opted out through Settings, verified the native preference changed before the hold ended, then released the turn. **No additional product request** occurred. Standalone availability remained enabled. |
| Stale disablement | Repeated with a standalone turn and actual Disable control. No additional product request occurred. Enable installed version restored availability without silently restoring Architect opt-in. |
| Active-preserving revision | Conversationally revised to target B while active revision 4 still addressed A. After separate B credentials/CA were saved, an authenticated A read still succeeded and B had received no product requests. |
| Explicit replacement | Inspected the destination/principal authority comparison, safely tested B, acknowledged the replacement, and activated revision 7. Subsequent authenticated reads reached B. |
| Persisted independent draft | Saved draft revision 8 with a different read-review decision while active revision 7 retained its own decision. The installed connection stayed enabled. |
| Restart and no replay | Left a B write undecided, terminated/restarted the actual app with the same isolated profile, and verified draft 8, active 7, configuration, enablement and Architect preference persisted. The vault was locked, no approval modal was restored, and B had no PATCH or receipt. |
| Post-restart execution | After unlocking the test vault again, authenticated JSON, literal text, XML and typed binary-metadata reads succeeded against B. No executable approval or graph continuation was restored. |
| Native file selection | Used the actual OS chooser, set and read back the exact owned proof path in its `PathTextField`, then opened it. The app staged `upload-proof.bin`, 29 bytes, with the expected hash. No model path/byte shortcut was used. |
| Exact multipart upload | Matched the native file metadata/hash and request destination before approval. The service's strict multipart validator accepted the exact proof bytes and recorded receipt 1 on B, with the same whole-request hash as the native preview. |

The first automation pass accidentally reviewed a POST as non-mutating by indexing controls. Native change proposal admission correctly refused it and sent no request. The operator selections were corrected by their rendered labels, then saved/tested/reviewed and explicitly activated as revision 4. This was a test-operator correction, not a bypass or production-policy change. An earlier misfocused chooser-keyboard attempt hit the native file-size guard and did not count as successful file selection; the successful case required exact path readback plus matching returned filename, size and hash.

## Independent request evidence

- Approved JSON `after` body SHA-256: `3f2556ccd71d0ea88390eb795476abc84a4386016438fdc528f58f542d66b173`.
- Explicit JSON `before` reversion body SHA-256: `c9532622fe948bd9367ce859b6a644d67b85278a8da6a167bd58538944b0f228`.
- Approved URL-encoded form body SHA-256: `e4f645fb4b14edbe507f1ad37643ec807aad66b084679058c0ddb2d2a1d78327`.
- OS-selected file SHA-256: `1aa5086c11a62852aa4847a545959e720e6340f1a60557f4a955e677da053b6f`.
- Approved multipart request SHA-256: `bf8430ec2f1658a1a97999b0716910b71153a2826ccbaf84c6e104036c114c1e`.
- Final target A: name `before`, receipt 6, 13 product requests including five approved PATCHes.
- Final target B: name `before`, receipt 1, seven product requests including the approved upload and **no PATCH**.

Receipts are fixture audit counters, not rollback or exactly-once guarantees. All test app/server processes were stopped after the final observations. The inspected local native approval screenshot is not committed because the full window contains unrelated OS prompt metadata.

## Regression evidence

- Native custom-integration scope: **142/142 passed**, including the actual fixture export → public importer → runtime-save regression. That new case first failed on the unsupported fixture contracts, then passed unchanged after the fixture-only correction.
- The final complete frontend run passed **3,580 tests in 425 files**, including the new connection-hint regression and structural-color/theme-contrast checks.
- The corrected connection-hint regression and related mounted settings tests passed **42/42**; production TypeScript passed. These use synthetic IPC and do not establish native execution.
- Final production frontend build passed.
- An isolated recheck of the two previously failing tracked Python scenarios plus one adjacent NDJSON regression passed **3/3**, using an empty HOME and no inherited service credentials.
- The final complete **committed sidecar suite** passed: **4,485 passed, 62 skipped, 12 subtests passed** across all 235 tracked test files. Test inputs used an empty HOME and no inherited service credentials. Selecting the Git-tracked test inventory explicitly excludes the unrelated untracked prototype; it does not silently skip a committed failing case.
- The final complete Rust-library run passed: **1,203 passed, 39 ignored, zero failures** across all 1,242 cases. It used an isolated HOME/TMPDIR beneath trusted ancestors and outside any Git repository, with inherited service credentials removed. Targeted preflights also passed: course-media security 2/2, Git awareness 8/8 and Git metadata 3/3. Earlier harness locations either traversed world-writable `/private/tmp` or put non-repository fixtures inside the checkout; those environment mistakes were corrected without modifying guards or assertions.
- The earlier unisolated complete sidecar run had 4,486 passed, 61 skipped and three failures. One failure is in a preexisting **untracked, unused prototype** (`integration_builder.py` and its test), not the production native Builder. Those user files were preserved unchanged.
- The complete Rust integration/all-target Clippy commands previously failed on existing firewall-migration harness imports and warning debt. The affected firewall tree, migration-path trust module and standalone harnesses are byte-identical to the pre-Builder parent/main (`001af86f`); the relevant firewall work originated in `3a1cb410`. These failures are not silently suppressed or represented as green by a passing scoped run.
  - `src-tauri/tests/firewall_migration_source_rows_test.rs`: its standalone module graph omits the `source_evidence` module/re-export required by the included source.
  - `src-tauri/tests/firewall_migration_files_test.rs`: its standalone vault shim omits the `VaultLock` export required by the included source.
  - The remaining strict Clippy run reported 26 library and 30 test-library baseline errors, including unfinished firewall API/dead-code and duplicate-module findings. No blanket suppression was added.

Accordingly, **native lifecycle and feature regression evidence is PASS. The blanket all-target repository/closure criterion remains blocked by the unchanged firewall integration-harness and Clippy baseline until those blockers are resolved or explicitly accepted.** This report does not silently waive that criterion. No GitHub issue closure, push or PR is implied.

## Reproduction boundaries

Use the committed test-only fixtures under `sidecar/tests/fixtures/issue_33_*` with their documented help/self-check options. Expanded provider self-checks need the installed sidecar Python. Keep the unique native acceptance identifier, isolated HOME, exact permitted `http://localhost:1420/` origin and initial-empty attestation. Reuse the same bridge across same-profile restarts; never use the normal application profile. For the complete Rust-library suite, place the isolated HOME/TMPDIR under trusted non-writable ancestors **and outside a Git repository** so both security and non-repository fixtures retain their intended semantics.

Native GUI runs require an unlocked desktop. Do not disable or bypass OS lock/privacy protections. Scope accessibility operations to the exact owned window/control; do not enumerate application menus, Recents or arbitrary file listings. Verify the owned chooser path before confirming a selection. This run needed a dedicated isolated launcher and typed driver; capturing that setup with `/run-skill-generator` is recommended before future repeated native runs.

Operating instructions and supported-format/authentication limitations are in [Agent Builder](AGENT_BUILDER.md).
