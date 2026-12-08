# Fixture-backed assessment review (T11.1)

## Boundary and API

`src/features/firewallMigration/AssessmentReviewPanel.tsx` exports
`AssessmentReviewPanel({ view, onProposeSelection })`, `AssessmentReviewView` and
`MigrationFeature`. It is **unmounted**: no App, menu, tab, IPC or native integration.
Protected IPC remains blocked by the security gate. This slice does not make the
workspace reachable or deliver the full T11 product.

The readonly view is a minimized presentation projection, not a full assessment,
AST, source import, validator or execution contract. Its fields are:

- `selected`: caller-owned **explicit** category selection, using the eight frozen
  canonical feature IDs; never union source dependencies into this field.
- `approvedDependencies`, `excluded`: optional readonly canonical-feature arrays
  for backward-compatible fixtures. The producer must always supply both from
  validated scope, keeping explicit selections, source dependencies and exclusions
  separate. Source dependency inclusion is unverified, not target reuse proof or
  authority. With either new field supplied, categories without scope facts display
  Unknown, not Excluded. With both absent, legacy selected-only inputs retain their
  proposal-only exclusion display; these are not approved source-scope facts.
- `discovered`: optional per-category nonnegative item counts, or null/absent for
  unknown. The future trusted adapter must count unique entry items in the
  validated v3 inventory, within the reviewed context/category. Never count
  statements, component views, resources or issues as supported items. Schedule
  counts may be supplied separately using the presentation-only `schedules` key.
  This key is NOT a canonical selectable feature ID.
- `dependencies`: explicit minimized dependent/required canonical feature IDs
  and an inert reason, justified by retained source dependency facts. Do not
  infer absence of dependencies from an empty array or invent default edges.
- `blockers`, `questions`: minimized source-derived inert text, not raw source
  labels, LDAP DNs, unknown operands, endpoints, credentials or source config.

There is no source-to-view adapter in this slice. The caller must supply a trusted,
validated and minimized projection; this component does not establish source
integrity or duplicate Python's security validator. Tests use only synthetic
views, not private source/projected values. Raw v3 objects must not be passed as
props. The view deliberately contains no API/target readiness flag.

## Frozen semantics

Grounding: execution plan T11 and section 1.4; frozen `contracts.schema.json`
feature enum; `assessment_v3.schema.json` and installed `assessment_v3.py`
composition/projection. The plan defines **eight** selectable categories, while
v3 has **nine components** (IPv4/IPv6 are separate components). The ninth UI
card is read-only schedules/retained-policy semantics, not a fabricated feature.
Schedules, enabled state, logging and defaults are not independent unsafe toggles.

V3 does not provide certified per-category supported/unsupported totals. These
are explicitly Unknown, even with zero issues or normalized source resources.
Select-all-supported is disabled with an explanation; no feature is auto-selected.
Discovered zero is distinct from absent/null. Mandatory identity capability,
effective/absolute behavior and target equivalents remain unresolved. Source
coverage is always partial and assessment-only; execution is not admitted.
Target validation, deployment and live enforcement are separately Unverified.
Objects-only scope is explicitly not a cutover or traffic-equivalence certificate.

Every checkbox and clear action calls only `onProposeSelection` with a new
canonical-order category array. Rendered selection changes only when the caller
supplies new props. Required excluded dependencies stay excluded and visibly
blocked; including one remains unresolved, not approved. No hidden dependency
inclusion, persistence, target reuse decisions, approval, generation or execution.

## Presentation and verification

Native labeled checkboxes/buttons support keyboard operation; buttons never
submit an enclosing form. Existing surface/text/border tokens, visible focus,
wrapping controls, and auto-fit cards support narrow containers. Source text
uses React text children only, never raw HTML, Markdown, shell or template
execution. Each diagnostic/dependency list renders at most 50 entries and
explicitly discloses incomplete review if truncated. A full paginated review is
outside this bounded slice and must precede any future approval integration.

TDD: first wrote eight behavior tests and an exported, renderable inert section
stub; targeted Vitest produced **8 runtime assertion failures**, not import,
syntax or dependency errors. Implemented the presentation and reran successfully.
Additional regressions cover caller-owned dependency exclusion and bounded lists.
The existing `CanonicalBytes.test.ts` is untouched.

Commands (no installs, app/native builds or live access):

```sh
bunx vitest run src/features/firewallMigration --exclude '**/.worktrees/**'
bunx tsc --project tsconfig.build.json --noEmit
bun run test
```

Final scoped result: **19/19 passed** (10 presentation tests plus 9 preserved
canonical-byte tests). Production TypeScript check passed. The broad `bun run test`
passed structural-color and theme-contrast checks, then failed: **205 failed /
593 passed suites; 1 failed / 5036 passed tests**. Archived `.superpowers/` test
copies have missing imports, and the existing telemetry `browser-config.test.ts`
hit its 5-second timeout. No unrelated files or exclusions were changed. The
broad run began before the final two presentation regressions were added; the
final scoped run includes both. No all-frontend-green claim is made.

The targeted command retains Vite's configured exclusions, including e2e,
node_modules, dist and both worktree paths. Test fetch/Tauri invocation traps
forbid access. This is DOM behavior verification, not measured browser layout,
contrast certification or live product verification. The coordinator records the
final run counts, broad-suite outcome, independent review and freeze acceptance.

## Review repair: dependency summaries beyond the detail limit

Independent review identified that a known blocked dependency after row 50 was
represented only by the generic truncation notice. A new dependency regression
file first reproduced **2 runtime assertion failures** (51st identity dependency;
mixed excluded dependents/duplicate required categories). The panel now scans
all supplied dependencies once and summarizes the blocked edge count and unique
excluded required categories in fixed canonical order, independent of the 50-row
detail limit. Excluded dependents do not contribute; selected required categories
remain unresolved rather than certified. This adds only fixed-eight-category
sets and a counter; no hidden inclusion or authority change.

Post-repair targeted result: **21/21 passed**, production TypeScript check passed.
Original presentation tests, canonical-byte tests and CSS are unchanged. Broad
archived-suite failures were not rerun or altered. The component remains unmounted.

## Coordinator verification and synthetic browser measurements

The coordinator independently reran the repaired scoped set: **21/21 passed in
1.44s**; production `tsc --project tsconfig.build.json --noEmit` passed. Independent
React recheck matched the frozen hashes and found the hidden-identity dependency
finding resolved; the separate scoped TypeScript/privacy review found no concrete
regression. These results do not make the failed broad frontend suite green.

A supplemental active-source run, `bunx vitest run src --exclude
'**/.superpowers/**' --exclude '**/.worktrees/**'`, passed **378 files / 3163 tests
in 53.26s**. This explicitly scoped out archived copies without changing test
configuration; it did not test every location included by `bun run test`. Non-fatal
JSDOM navigation diagnostics and a missing Monaco source-map warning remained
visible. The configured broad-suite failure above is not erased by this result.

A separate synthetic-only localhost fixture ran in fresh Chromium 151.0.7922.34:

| Viewport | Document width | Measured control bounds | Horizontal overflow |
|---|---:|---|---|
| 375px | 375px | 16–359px | none |
| 1280px | 1280px | 16–1264px | none |

All 19 measured controls were inside the viewport. Keyboard focus and Space emitted
`network_objects` plus `access_policies` without hidden identity inclusion. Partial,
unknown and unverified labels, the 51-blocked-edge summary, and incomplete-review
notice were visible. No console/page errors or external requests were recorded.
Evidence: `/tmp/assessment-review-browser.p8AeCiWI/evidence.json`. The fixture server
and fresh browser closed; generated cache is absent. The coordinator read the
measurements, inspected retained files and found no matching fixture processes.
No product App, Tauri/webview, protected IPC, real assessment or persistent browser
profile was used. This is measured fixture layout, not contrast/accessibility
certification or product-flow security verification.

## Additive scope seam (T11)

Checkboxes remain checked only for explicit `selected` entries; toggle and clear
callbacks propose only that explicit selection, never hidden dependency additions
or removals. All eight categories distinguish Selected, Included as source
dependency (unverified), Excluded and Unknown. Dependency summaries (including
rows beyond the detail cap) and details use active = selected UNION
approvedDependencies for both endpoints. Missing active requirements remain
blocked; unknown required scope is labeled separately from explicit exclusions.
Included dependencies remain unresolved. Objects-only warnings use active scope,
not just the explicit proposal. No zero count establishes readiness.

Actual TDD: the new `AssessmentReviewPanel.scope.test.tsx` produced **7 runtime
assertion failures** against the unchanged panel (not missing imports/types), then
**40/40 targeted feature tests passed**, preserving all **33 existing tests**.
Production `bunx tsc --project tsconfig.build.json --noEmit` passed. No broad suite,
app/build, network or live adapter verification was performed. This is still an
unmounted synthetic fixture seam, not source-adapter/IPC/wizard readiness.

Coordinator rerun: **40/40 passed in 1.73s**, with production TypeScript passing.
Independent scoped React recheck found no introduced issue in the additive seam.
A subsequent combined fixture used actual minimized JSON from the validated
synthetic v3 producer and verified this new scope distinction at 375px and
1280px in Chromium 151.0.7922.34. No overflow occurred; source dependencies stayed
unverified and unchecked as explicit selections, while NAT selection callbacks
did not inject identity. Producer/panel/CSS/JSON hashes matched before/after.
Evidence: `/tmp/review-producer-browser.Dpt57wUh/evidence.json`; owned browser,
server and cache were cleaned. This is not product or protected-IPC verification.

## Remaining gates

No source import/parsing/file picker; no Tauri invoke, target/agent calls,
network, telemetry, storage, credentials or data acquisition. No persisted
selections, reimport reconciliation, approval invalidation, target mapping,
manifest/action integration, exports or accessible product entry point. Security
review and separately approved integration must precede mounting. Nothing here
bypasses the protected-IPC gate or authorizes live access.
