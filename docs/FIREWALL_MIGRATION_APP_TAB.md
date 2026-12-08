# Firewall migration source-assessment tab

## Handoff boundary

New frontend surface only; not mounted by this change. Main owns App/tab-store/menu integration and native command registration. Existing review panels, `sealedInvoke`, dependencies, source workers and native security code are unchanged by this work.

```tsx
<FirewallMigrationTab
  onOpenVaultSettings={() => /* main opens existing Vault settings */ undefined}
  onIdentityChange={({ projectId, snapshotId, job }) => /* optional opaque-ID persistence */ undefined}
/>
```

Both callbacks are optional. Identity notifications happen only after an explicit import, saved-project selection or actual native job receipt. The tab never restores or starts analysis automatically on mount. Do not persist vault names, contexts, projections, draft answers or decrypted views through the identity callback. No passphrase UI, second key cache, credential storage or fake create/unlock success is introduced. MVP vault creation/unlock uses existing Vault settings, then explicit refresh.

## Frozen native API

`native.ts` exposes `migrationNative` over the existing authenticated `sealedInvoke(operation, payload)`. It checks minimum DTO types and identity/binding coherence, projects known presentation fields only (including nested rows), and turns failures into owned `MigrationNativeError` codes with fixed friendly messages. It is not a replacement for Python schema/security validation or native authorization. Authenticated null/missing data is rejected for every used object-returning operation.

- `capabilities()` → source-assessment-only capabilities; target writes must be false.
- `vaults()` / `listProjects()` → validated lists; neither selects the first item.
- `chooseImport(envelopeId)` → dismissed or receipt only. No paths, file inputs or source bytes in JavaScript. Import and discovery are separate actions; failed discovery retains the receipt.
- `start({projectId,snapshotId,kind,context?,bindUnwrapped?,selected?})` → actual `JobIdentity`. Analysis requires explicit context and at least one canonical category.
- `status(identity)` / `cancel(identity)` → every returned project/job/attempt/generation must match the request. Cancellation requested is not cancellation completed.
- `review(identity)` → `{kind:'discovery'|'assessment',view}`. Assessment view is exactly the existing workspace's `assessmentView`, `questionsView`, `requirementsView` contract. Requirements and questions must share a binding.
- `reassess({identity,baselineBinding,selected?,answerProposals?})` → actual new identity. `baselineBinding` is `{sourceSha256,contextKey,assessmentDigest}`. Submitted answer rows are unique, non-null and fully baseline-bound.

Create/unlock wrappers are intentionally omitted: the coordinator confirmed those broker operations currently return `FW_MIGRATION_USE_VAULT_SETTINGS`. Their reserved transport operation names are not new working UI promises.

## State and interaction guarantees

- Supported native capabilities and WebCrypto are required. No chooser is offered on unsupported platforms or without WebCrypto.
- Vault selection starts empty. Saved source projects also require explicit selection; selecting one observes its existing job only and never calls start/import.
- Context starts empty. Wrapped contexts must come from discovery. An unwrapped source requires an explicit global/VDOM choice, an actual typed VDOM name where applicable, and a separate binding checkbox. Names are never inferred from filenames.
- The eight canonical categories initially are explicitly selected, with visible explanation that this is not support certification. No automatic dependencies; empty scope is editable but cannot start analysis.
- Compact tokens such as `7.00` are labeled observed configuration tokens, not full OS releases. Completeness, authenticity, target equivalence and effective behavior remain unverified.
- One non-overlapping status request at a time; next request approximately one second after an active response. Terminal/error/lock/unmount/source replacement stops the loop. Exact identity plus source epoch rejects stale completions. A received job whose first status is pending also blocks duplicate starts.
- Unmount never calls native cancellation. Locked status clears discovery, assessment and answers; unlocking and explicit refresh are required to read again. Terminal results are not polled in the background; use explicit job refresh for a later lock/read check.
- Existing workspace remains proposal-only. Answer edits do not launch jobs. Parent memory folds latest answers/null clears into one active map. Scope edits clear answer drafts; scope proposals remain inert until the app's separate **Run reassessment** button. **Reassess with draft answers** is likewise explicit. No pending job is claimed before the actual native receipt.
- All decrypted views, context labels and answer drafts remain React memory only. No browser storage, events, telemetry, terminal invocation, agent/RAG handoff, target writes or source/credential logging. Known-field projection prevents unexpected backend raw source/model/input fields from being spread into workspace props.

## TDD and verification

All tests mock the native/transport boundary; no actual invoke, network, chooser, source file, native profile, keychain or credentials were accessed.

Observed RED runs (not missing-import failures):

1. `bunx vitest run src/features/firewallMigration/FirewallMigrationTab.test.tsx --exclude '**/.worktrees/**'`: **11 failed** against an existing renderable tab stub; expected vault/context/workspace UI was absent.
2. `bunx vitest run src/features/firewallMigration/native.test.ts --exclude '**/.worktrees/**'`: **1 failed / 23 passed** before adding the analysis context/nonempty-category guard; an actual invalid start request was accepted.
3. Tab suite: **1 failed / 14 passed** before blocking duplicate start while the initial job status was still checking; the actual start button remained enabled.
4. Native suite: **1 failed / 24 passed** before allowlisted projection; unexpected synthetic `PRIVATE` source/model/input fields actually leaked into the returned view.

GREEN verification:

- `bunx vitest run src/features/firewallMigration --exclude '**/.worktrees/**'`: **131/131 passed**, 13 files. Existing **91** tests preserved; **40** new tests (25 native, 15 tab).
- `bunx tsc --project tsconfig.build.json --noEmit`: clean. An intermediate TS2352 on the first allowlisted-projection implementation was fixed with validated typed inputs and typed field picking, then this command passed.

No broad suite, dependency installs, app builds, live probes or commits were run. Live native integration, real OS chooser/vault behavior, actual large-file processing, rendered layout, accessibility tooling beyond semantic controls/RTL, and main's eventual mount are not verified here.

## Existing API freeze hashes

SHA-256 observed for the unchanged existing frontend boundary files:

| File (`src/features/firewallMigration/`) | SHA-256 |
| --- | --- |
| `AssessmentReviewPanel.tsx` | `a038c2dbd58ff4bffb538d7d289c1e0d2abd33ea33d796c979ec344a386e7530` |
| `MigrationReviewWorkspace.tsx` | `c12207c90c538fdfa10bdafa144756723bcffcfbb1c079233e4958e8039d59f6` |
| `RequirementsReviewPanel.tsx` | `54682ad87f10c366a7b5229e6bec629cca0ba3f66335bf6bf98be2ab34332cbf` |
| `SourceQuestionsPanel.tsx` | `d1db28fcdbe94cc71e39f1d1cf8492044a83a2ab6850802cc04822eb989aa25b` |
| `sealedInvoke.ts` | `6f25ce3d79e03351f0447a1a1c43ec8a5f90d5d5b32594849dd615975f789d5c` |

Do not register `firewall_migration_call` based on frontend test success. Actual SDK origin authentication, CallerPolicy, native navigation veto and the independent security conditions remain main/native responsibilities before registration.

## React review follow-up (narrow thaw)

Only `FirewallMigrationTab.tsx`, new `FirewallMigrationTab.review.test.tsx` and this document are changed in this follow-up. Native facade, original 40 new tests and existing 91 tests remain untouched by this worker.

Three actual runtime RED cases reproduced in the real component with mocked native boundary: **3/3 failed** before fixes. A vault-list refresh detected a lock but a pending review populated old decrypted state again after unlock; manual refresh produced three status calls while the first was unresolved; a replacement source inherited an unchecked category. Fixes:

- A shared lock invalidation path advances the source epoch and clears views/drafts, so no pending pre-lock review/status/action can revive old decrypted state. Unlock/list refresh does not reread a result; explicit fresh job refresh is required.
- A shared per-tab status-flight reference coalesces same-identity refreshes. Different identity or post-lock epochs wait for the old request to settle, then make a fresh read, never reuse its result. Effect cleanup alone is not treated as request cancellation. No source job is cancelled.
- Actual source reset restores all eight explicit categories. Routine polls/job refreshes and dismissed source choosers preserve the current selection.

New review suite adds the three regressions plus a positive strict-serialization/stale-generation check. `bunx vitest run src/features/firewallMigration/FirewallMigrationTab.review.test.tsx --exclude '**/.worktrees/**'`: **4/4 passed**. Production `bunx tsc --project tsconfig.build.json --noEmit`: clean.

The coordinator inspected and corrected the old test `ignores stale status from an older generation after explicit project selection` with ordering-only changes: assert one status call, resolve the stale old locked result before awaiting the new workspace, and retain all prior stale-ignore, exact-newer-review and no-cancel assertions. Strict maximum one status request across identities remains unchanged. This worker did not edit production or tests during this documentation-only update.

Current coordinator-reported verification (not rerun by this worker):

- Feature suite: **135/135 passed**, 14 files, 2.58 seconds.
- Production TypeScript: **passed**.
- Active `src` frontend suite: **3,269 passed**, 390 files, 49.41 seconds, with explicit `.superpowers`/`.worktrees` exclusions and existing JSDOM navigation/Monaco source-map warnings.
- Python suite: **1,987 passed**, 52.44 seconds.
- Independent React recheck: **all three findings resolved**.

Native compilation and live App verification remain pending disk/security gates; frontend test success does not waive those gates.

## Canonical lock denial and existing lock notifications

A later security check confirmed native uses `FW_MIGRATION_LOCKED`, while the UI recognized only the older `FW_MIGRATION_VAULT_LOCKED` alias. The shared `isMigrationLocked` predicate now recognizes both owned codes. Both the fixed friendly-message mapping and the tab's existing lock/epoch invalidation use it. No raw native error data or cause is exposed.

New `FirewallMigrationTab.lockCode.test.tsx` exercises mocked `sealedInvoke` → actual native facade → real tab: **3 failed / 1 passed RED**, then **4/4 GREEN**. Canonical native denial from either reassessment or review clears the already-open assessment and answer drafts. Unlock/refresh does not revive the old view; a fresh explicit review is required, with empty drafts. The alias remains supported.

The tab now reuses two existing app lock-observation paths, without changing their owners:

- `useVault.subscribe` observes removal of the selected envelope ID from `unlockedIds`. Existing explicit menu/Vault locks update this store after native success.
- An ID-only listener for existing native `vault://auto-locked` is registered while a vault is selected in a native Tauri runtime. This does not depend on Vault settings being mounted. Only a matching selected envelope invalidates memory; unrelated IDs are ignored. Async registration that completes after cleanup is immediately disposed, and active listeners/store subscriptions are removed on unmount. Registration failure conservatively clears decrypted views and asks for an explicit vault refresh.

Both paths call the existing lock invalidation, clear decrypted views/drafts and advance the epoch. They do not read source data, poll vault status, cancel jobs, auto-reread on unlock, add event types, emit source-carrying events, or add storage. Receipt and opaque job identities remain available. This is **event/store-observed clearing**, not a claim of universal immediate awareness of locks in other processes or channels that do not notify this app.

New `FirewallMigrationTab.vaultNotifications.test.tsx`: **3 failed / 1 passed RED**, then **4/4 GREEN**, covering explicit store lock, existing native auto-lock without VaultTab, unrelated IDs, no auto-read on unlock, empty drafts after explicit refresh and late listener disposal. All boundaries are mocked; no actual native event subscription or source access occurs in tests.

## Unknown-liveness reconciliation denial

`FW_MIGRATION_RECONCILIATION_REQUIRED` now has the fixed message: “Previous work has unknown liveness and requires reconciliation before starting another job; cleanup is unconfirmed.” New `native.reconciliation.test.ts`: **1 failed RED → 1 passed GREEN** through the mocked sealed transport/native facade. No recovery, stop, replay, adoption or safe-repair action is offered; broader policy remains deferred. Owned live work retains its existing busy message.

Latest worker verification after these additions:

- `bunx vitest run src/features/firewallMigration --exclude '**/.worktrees/**'`: **144/144 passed**, 17 files, 2.83 seconds. No pre-existing test file was edited by this worker.
- `bunx tsc --project tsconfig.build.json --noEmit`: **passed**.

These supersede the frontend-only scoped counts above; broader coordinator suite results remain attributed to their earlier run. Native compilation/live App gates remain pending; no builds, installations, native/source probes or commits were performed.
