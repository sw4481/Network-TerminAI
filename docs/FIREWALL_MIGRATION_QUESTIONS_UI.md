# T11.2 bounded source-question presentation

## Scope and contract

`src/features/firewallMigration/SourceQuestionsPanel.tsx` is an unmounted, pure React presentation component. It reuses AssessmentReviewPanel.css without modifying it. No App/menu integration, IPC, native/Python changes, persistence, network, telemetry, LLM, analysis input, or source forwarding is included.

The parent supplies readonly minimized binding (`sourceSha256`, `contextKey`, `assessmentDigest`), question views and bound proposals. Question IDs are opaque. Titles/reasons/display answers must be minimized presentation text, not raw source config, endpoints, DNs or credentials. This slice provides neither a raw-v3 adapter nor schema/security validation. The future parent must derive views from validated frozen v3; callers must not label relationship/candidate mappings as enum questions.

Frozen assessment_v3.py references reviewed: v3_question (138–142), answer alternatives (152–163), projection (450–494), and finite question validation (875–917). Enum choices belong to NAT missing modes, identity missing values/directory attestations, and inspection missing controls. Relationship answers use candidate IDs, not enum choices. No candidate list is accepted here. Existing eight feature IDs remain untouched; this component introduces no feature category.

## Behavior

- Only unanswered enum-choice views with 1–16 supplied choices and no reimport requirement offer a labeled native select. Placeholder is explicit; there is no default answer or value coercion.
- The callback emits the exact provided binding, question ID, and literal whitelisted choice. Clearing emits `choice: null`, not a semantic answer. It emits proposals only, never approval or a material override.
- Controlled drafts are shown only for exact source/context/assessment binding and currently offered choices. Reimport/context/digest changes do not reuse stale drafts or trigger callbacks. Proposals form an ordered readonly history: the last matching question plus full binding wins, using nonmutating reverse iteration. Later entries for other source/context/digest bindings or other questions are ignored. A latest matching null clear returns the placeholder, not an older answer or a semantic answer. The parent must discard stale drafts; this component does not persist or rewrite them.
- Reimport, relationship/ambiguous mappings, empty and oversized choices have no freeform bypass. Answered source facts have no editing control and explicitly lack independent verification; missing display answers are not invented. Offered `unknown` remains unresolved.
- At most 50 questions render. The all-question summary counts unresolved and reimport requirements across the entire input; proposals never decrease the unresolved count. Answered `unknown` is included as unresolved when that display value is supplied. Answered status alone is not verification. Answered facts without a supplied display answer also remain in the unresolved count; the actual answer may be unknown.
- Titles, reasons, choices and supplied answers are inert React text. No HTML interpretation or links are created.
- Source coverage, effective behavior, target equivalence and AD enforcement remain unresolved. No readiness claim exists even for an empty question list. Future native integration must independently validate question/source/context/decision again.

## TDD and verification

No installations, setup reruns, broad test suite, app/native builds, browser downloads, protected IPC probes, commits or configuration changes.

1. NEW tests plus actual renderable heading-only stub: `bunx vitest run src/features/firewallMigration --exclude '**/.worktrees/**'` → exit 1; 4 files, 9 failed / 21 passed. Failures were runtime missing controls/status/group assertions, not missing imports.
2. Implementation: same command → exit 0; 4 files / 30 tests passed (including 9 new cases).
3. `bunx tsc --project tsconfig.build.json --noEmit` → exit 0, no diagnostics.

New tests cover explicit placeholder/no automatic callback, keyboard focus and native select interaction, exact binding/literal and clear callbacks, all three stale binding dimensions, choice whitelist/unknown, reimport/relationship/ambiguous/empty/>16 cases, answered-without-invented-display, inert injection strings and >50-question global summary. Network and IPC are forbidden by test spies.

Known limits: no mounted wizard, validated adapter, full schema/security validator, actual decision application, native revalidation, paging beyond 50, real-browser layout/keyboard verification, or live source/target verification. Earlier unrelated broad-suite archived import and telemetry failures are not addressed or rechecked.

## Review2 narrow thaw evidence

Initially only SourceQuestionsPanel.tsx, NEW SourceQuestionsPanel.review.test.tsx and this evidence were changed. Main subsequently authorized exactly one fixture-only exception in the original nine-test file, detailed below.

- Actual runtime RED with the new review tests: scoped command exit 1, 3 failed / 30 passed. Failures showed missing-display answered facts counted as resolved, an older choice overriding a later choice, and an older choice overriding a later null clear.
- After minimal fixes: scoped command exit 1, 32 passed / 1 failed. All three review tests pass, including known displayed answer counting, other binding/question entries ignored, readonly arrays unchanged, latest choice and latest clear.
- The intermediate remaining failure was the original truncation fixture: its first 50 answered questions omitted display answers yet expected unresolved=2. The corrected conservative rule necessarily reported unresolved=52.
- Main explicitly authorized ONE fixture-only exception: the 52-row truncation fixture now supplies `displayAnswer: i < 50 ? 'active_directory' : undefined`. This restores its intended setup of 50 known answers and two unresolved hidden questions. All existing assertions, test count and semantics remain unchanged. No expected-count change, deleted test, weakened assertion or compatibility workaround was made. The separate review regression retains proof that absent displays remain unresolved.
- Original nine-test file SHA-256 before exception: `3062b6f264dc4e6f34c3d46fce6128b35551cda6719b0b207ed37e23e27d15e8`; after exception: `ad79c9dc2d3d74497239f3b0b6241cd5cb430eba56b2cf231befad5283598dd4`.
- Final scoped command after authorized fixture correction: exit 0, 5 files / 33 tests passed. Final production TypeScript check: exit 0, no diagnostics. Affected files refrozen for main review; browser verification remains pending.
- Production TypeScript check remains exit 0, no diagnostics. No browser check performed; prior browser reader was held on old frozen source.

## Coordinator final verification

The coordinator independently reran the final scoped set: **33/33 passed across
5 files in 6.47s**, and production TypeScript checking passed. Independent static
recheck matched the final panel and test hashes, resolved both findings, and found
no new scoped issue. The separate initial TypeScript/privacy review was clean.
No broad-frontend-green or mounted-wizard claim follows.

Final frozen-panel synthetic browser verification passed in Chromium 151.0.7922.34
at 375px and 1280px. Document widths equalled viewport widths; all 50 fieldsets and
the select stayed inside 16–359px and 16–1264px respectively. Keyboard proposals
carried the complete synthetic source/context/assessment/question binding. Latest
bound updates and appended clears applied; stale source/context values returned
to the placeholder. Missing-display unresolved counts, unknown warnings, reimport
summaries and non-editable answered/relationship rows were checked. No console or
page errors or external requests occurred. Panel SHA-256 before/after remained
`d1db28fcdbe94cc71e39f1d1cf8492044a83a2ab6850802cc04822eb989aa25b`.

Evidence: `/tmp/source-questions-browser.eGjj3DSU/evidence.json`. The coordinator
read the retained measurements and inspected cache absence; owned fixture browsers
and servers closed. This subsequent fixture verification supersedes the earlier
browser-pending limitation only. It tested no product App, Tauri/native IPC,
persistent profile, real source/target, accessibility certification, or security
gate clearance. Generated fixture caches were removed; small synthetic evidence
remains. All other integration and authorization limits above still apply.

## Frozen existing-file SHA-256 baseline

All remain unchanged after verification:

- AssessmentReviewPanel.css: `04e7257233935c7e2a18710bff60fdc98de20f9233e41d6d72d2a77bf8d8198e`
- AssessmentReviewPanel.dependencies.test.tsx: `a01e17e31f50f64179a3aa5e71d8b9d12aab2945cc1b3ed3aee474b97a1a6877`
- AssessmentReviewPanel.test.tsx: `2869e0ea66917bd5d0b80f91a5a339e4a1609b1f3b1b4f1cca7c870184d4a3ab`
- AssessmentReviewPanel.tsx: `40329ec983f5fd015a54884b586587a1ea305ad2e03f8c299edfc23d5c2afd8d`
- assessment_v3.py: `9a3b285497c7fc4ad0447af5bc37062e95f8423c5a2426b01c5ed454581f15b9`
