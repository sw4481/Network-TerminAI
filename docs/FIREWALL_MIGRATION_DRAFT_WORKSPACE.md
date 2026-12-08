# Offline draft review workspace

## Boundary and API

`src/features/firewallMigration/MigrationReviewWorkspace.tsx` exports `MigrationReviewWorkspace` and its readonly props type. This is an **unmounted fixture workspace**, not full T11, a wizard, secure channel, approval surface or persistence implementation.

Input matches the existing minimized Python producer output:

- `assessmentView`: existing `AssessmentReviewView`, with `approvedDependencies` and `excluded` required (the producer always supplies both).
- `questionsView`: `{ binding: { sourceSha256, contextKey, assessmentDigest }, questions }` using existing question types.
- `onProposeScope({ binding, selected })`: explicit canonical categories only, on the Propose reassessment button; never silently includes source-approved dependencies.
- `onProposeAnswer(SourceQuestionProposal)`: current-question/full-binding-checked proposal; null clears the local choice and is not a semantic answer.

Props are trusted minimized projections, not full assessments or security-validation inputs. Python remains the source TCB. Future native code must independently validate source/context/assessment bindings, current scope, question and choice. No producer changes were made.

## Bounded requirements companion (T11)

Optional readonly `requirementsView` adds `{ binding: SourceQuestionBinding, requirements: readonly { id, component: 'identity' | 'inspection', family, label, status: 'UNVERIFIED' }[] }`; family is the existing eight-value identity/inspection vocabulary. The separate `RequirementsReviewPanel` accepts `{ binding, view?, staleForDraft? }`. The trusted producer owns fixed safe labels; this UI is not a native validator or source adapter.

Missing views or any three-field binding mismatch display Unknown/unlisted and suppress details synchronously. A present empty list explicitly observes zero, never coverage/readiness/absence proof. All rows count; only the first 50 details render, with truncation disclosure. Status is hard-coded UNVERIFIED, with no controls/callbacks. Source answers cannot verify prerequisites. Scope drafts retain matching source rows labeled PREVIOUS assessment, not fresh draft requirements, even while source questions are hidden. Existing target/AD/effective-behavior warnings and draft lifecycle remain unchanged. No App, IPC, remote connection or approval authority is added.

Runtime RED: old workspace ignored supplied requirement data (missing visible label); renderable panel stub failed all six new behavior cases. Coordinator GREEN: **55/55 passed in 2.08s**, preserving all 48 existing tests, and production TypeScript passed. Independent scoped React and TypeScript/privacy reviews found no concrete introduced issue.

The extended actual-producer companion fixture passed in Chromium 151.0.7922.34
at 375px and 1280px without overflow or out-of-bounds controls. It checked 41
read-only UNVERIFIED rows, missing versus empty data, a valid 76-row list capped
at 50 with all omissions disclosed, PREVIOUS scope-draft rows, stale-binding
suppression, discard/source reset and answered/reimport behavior. There were no
console/page errors or external requests; all source/data hashes matched before/
after. Evidence: `/tmp/migration-requirements-browser.LNW7dv/evidence.json`.
The coordinator read the results and verified cache/harness removal and no
matching process. Only synthetic projection/evidence remain. This supersedes
the companion's pending-layout limitation, not any native/App/security gate.

## Local draft lifecycle

The parent owns explicit checkbox selection and a Map with at most one pending proposal per current question, bounded by the producer's 1024-question contract. Unknown question IDs cannot grow this state. The complete eight-category vocabulary determines draft exclusions only; it is not a new assessed partition.

A JSON-encoded full binding tuple keys the inner component. Any source, context or assessment-digest change replaces all draft state before rendering the replacement workspace; no effect-based stale-frame reset or automatic callback is used. Commit-time liveness and scope epochs reject retained answer callbacks after unmount, scope edits and discard.

A scope edit clears question drafts, hides editable questions, invalidates carried dependency decisions for the draft and labels source counts/blockers/dependency facts PREVIOUS assessment. The CURRENT source scope summary is immutable and separate. Discard restores original explicit selection without reviving answers. Pending answers never change source answered flags or unresolved counts. No source acquisition, accepted analysis inputs, execution, approval, storage, LLM, IPC or network path is added. Persisted approval invalidation is not implemented or claimed.

The two existing panels and CSS are reused unchanged, retaining global unresolved/unverified warnings. Source strings remain React text. Existing 50-row panel display limits remain; no paging or generic store was added.

## Original workspace verification (before requirements companion)

- Actual runtime RED: renderable stub imported successfully; all initial 7 tests failed on missing visible controls/content, not missing imports.
- GREEN: scoped feature Vitest run, 7 files / 48 tests passed: all 40 existing tests plus 8 new workspace cases.
- Production TypeScript: `./node_modules/.bin/tsc --project tsconfig.build.json --noEmit` passed.
- New tests deep-freeze projection fixtures; verify immutable facts, multi-edit explicit scope, source dependency separation, answer latest/clear, scope invalidation/discard, each binding reset, unknown/wrong-binding/late callbacks, opaque `__proto__` ID, keyboard controls, inert text and fetch/native-call spies.
- Existing feature file SHA-256 values were recorded before implementation and match afterward; no existing files/tests were edited.
- Workspace production file: 87 lines; SHA-256 `222fee749af8cfa61f7b38b55ab09296dc2e9b0450b76bf2b6cbac6597105c63`.
- New test SHA-256: `0edd11c126cee50b02f8a9390cbae704f8ff9beaf73b9f1fe449a9e6ceebde99`.

No broad suite repeat (archived full-suite failures remain outside this step), builds, installs, network, native execution, commits or real data were used. Browser/layout review was pending at the author freeze; subsequent coordinator evidence follows. No App/menu mounting or secure transport/readiness claim is made.

## Coordinator verification

The coordinator reran the scoped set: **48/48 passed in 1.97s**, and production
TypeScript passed. Independent React review matched the production hash and
reran 48 tests without an introduced finding; the separate static TypeScript/
security review found no concrete issue. Neither review certifies native authority.

The production parent and both children passed a fresh Chromium 151.0.7922.34
synthetic fixture at 375px and 1280px using actual minimized producer JSON. The
primary and reimport variants had no horizontal overflow or out-of-bounds controls
(primary: 10 fieldsets/23 controls; reimport: 11/24). Horizontal bounds were
16–343px and 16–1248px. Keyboard answer/unknown/clear, multi-edit and empty scope
drafts, explicit full-binding proposals, discard without answer revival, actual
second-source resets, unchanged frozen props and answered/reimport read-only rows
passed. No console/page errors or external requests occurred; producer, parent,
children, CSS and JSON hashes matched before/after. Retained evidence is
`/tmp/migration-workspace-browser.Gusl7S/evidence.json` with synthetic `projection.json`.
The coordinator read the evidence, inspected cache/harness removal and found no
matching process. Owned browser and server closed; only the two small evidence/data
files remain. Browser checks did not exercise late imperative callbacks (covered
by unit tests), the mounted App, native IPC, targets or secure-channel clearance.
