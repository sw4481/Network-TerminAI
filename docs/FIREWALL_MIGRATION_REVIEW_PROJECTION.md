# Offline review projection

`sidecar/src/ccie_sidecar/firewall_migration/review_projection.py` exposes
`render_projection(assessment, analysis_inputs)`. Both arguments are already-decoded
JSON-compatible documents. Both must be version 3; the inputs must match the
assessment's source SHA-256, selected context, complete scope, and every one of the
nine component decision buckets. `None` and an empty decision bucket are distinct.

The producer invokes the existing public `validate_assessment_v3` and
`canonical_analysis_inputs` helpers before using source facts. It uses the existing
`assessment_v3_digest` and canonical byte profile. No parser, source resolver,
security validator, schema, protocol, artifact, storage operation, IPC, dependency,
or network operation is introduced. Existing modules and tests remain unchanged.

## Frozen display contract

The frozen `render_projection` output keys remain exactly:

```text
assessmentView: {
  selected: feature[],
  approvedDependencies: feature[],
  excluded: feature[],
  discovered: { <eight feature IDs>: number | null, schedules: number | null },
  blockers: fixed-owned-string[],
  questions: fixed-owned-string[],
  dependencies: { dependent: feature, required: feature, reason: fixed-owned-label }[]
}
questionsView: {
  binding: { sourceSha256, contextKey, assessmentDigest },
  questions: {
    id, component, title, reason,
    kind: 'enum-choice' | 'relationship' | 'ambiguous',
    choices: allowlisted-enum[], requiresReimport, answered,
    displayAnswer?: allowlisted-enum | 'unverified source candidate recorded'
  }[]
}
```

Scope states are copied independently; dependencies never auto-select anything.
`contextKey` is SHA-256 of canonical `selected_context`, not its raw VDOM label.
`sourceSha256` is the validated body's source SHA; without the original source it
is a structural binding, not a fresh source-byte authentication claim.
`assessmentDigest` is the existing v3 digest and changes when recorded decisions
change. The parent owns proposal history, stale-proposal comparisons, callbacks,
and any future integration. Pending proposals are not accepted by this API and
cannot become recorded answers. The producer does not mount any review surface;
all four review surfaces remain unmounted and confer no authority.

## Observations, not support or closure

Counts use unique inventory entry IDs, not resource, issue, or component-view
counts. IPv4 and IPv6 address entries share `network_objects`; schedules are
read-only observations, not a ninth feature. Table paths close the frozen
inventory classification gaps for `vip6`, `vipgrp6`, and `ippool6`. Recognized
inspection declarations reuse the existing `inspection._ROLES` path catalog,
including DNS profiles and profile groups; relevant inspection roots derive from
that catalog rather than an independently maintained root list. Policy witnesses
retained by identity/inspection do not inflate
those features' declaration counts.

Unresolved or conflicting owning-feature contexts, unresolved global interface
assignment, and relevant unclassified tables produce `null`, never a guessed
zero. For an unclassified relevant table the conservative ceiling is all counts
unknown, because no supported source fact assigns it to a narrower feature.
Counts do not establish support, coverage, equivalence, or readiness.

Dependency display mapping uses validated candidate IDs and their recorded table
paths. VIP-only policy destination candidates produce a NAT edge, ordinary
address candidates a network-object edge, and mixed candidates both. Missing
candidates do not fabricate edges. Existing typed policy intents retain identity,
inspection, and NAT witnesses. Static-route `device_id` and NAT `extintf`
witnesses produce interface edges. Feature pairs are deduplicated and use one
fixed reason label. This is display mapping only, not a second name/scope
resolver or semantic compiler. The existing inline classifier remains untouched.
A mandatory fixed warning says that witness edges, including an empty set, do not
establish dependency closure.

## Questions and non-authority

Question labels come from a fixed component/code catalog; source labels, field
names, candidate identities, addresses, directory DNs, endpoints, spans and raw
operands are never projected. Question IDs are validated opaque digests.
Reimport/unresolved questions are ambiguous; candidate relationships are not enum
dropdowns; only questions with declared enum choices offer enum choices.

`displayAnswer` joins the actual validated component decision records through
`answer.question_id`. Only a question's allowlisted enum value or the fixed
unverified-candidate label may appear. No answer is inferred from a proposed value,
question title, resource fact, or the `answered` flag alone. Missing displays stay
absent. Forged/inconsistent answers fail the existing validators rather than being
rendered as successful answers. A recorded directory declaration is not directory
product, membership, authentication, runtime or enforcement verification.

Only validated issues with `blocking: true` contribute source blocker labels.
Informational identity diagnostics and unresolved requirements are not relabeled
as source blockers. When requirements exist, a separate fixed summary warning
states that target/runtime requirements remain unverified and are not enumerated
by the overview. The frozen two-view API has no per-requirement collection.
The approved companion `render_projection_with_requirements(assessment, analysis_inputs)`
returns those same unchanged views plus a separate read-only collection:

```text
requirementsView: {
  binding: { sourceSha256, contextKey, assessmentDigest },
  requirements: { id, component: 'identity' | 'inspection', family, label,
                  status: 'UNVERIFIED' }[]
}
```

Its binding equals the question binding but is a fresh owned dictionary. Every
validated requirement is listed in source order using its actual opaque requirement
ID, one of the existing eight families, and a static code-to-owned-label catalog.
No code, owner label, candidate ID, source ID, value, span, endpoint or DN is copied.
An empty list means known zero; missing input data fails closed. Existing validators
require every requirement's `resolved` flag to remain false. The list grants no
acknowledgement, checkbox, approval, native authority or verification; informational
issues and source questions are not promoted to requirements or blockers.
Global AD/target-unverified UI messaging remains mandatory; none of this producer's
facts can replace it. The summary `questions` strings include review warnings;
only `questionsView.questions` contains actual answerable source-question records.

## Bounds and errors

Before validation/canonical allocations each input is conservatively charged
against a private 16 MiB / 250,000-node budget (depth at most 32). These are private
producer limits, not new public schema or protocol versions. Before indexes or
view rows are allocated, output is reserved at 16 KiB plus 1,536 bytes per source
question, with at most 1,024 questions and a 2 MiB output ceiling. Finite fixed
catalogs, eight features and deduplicated feature pairs bound the remaining rows.
The companion alone adds a private cap of 4,096 requirement rows and reserves
1,024 bytes for its binding/list plus 1,024 bytes per requirement against that same
2 MiB ceiling, in addition to the complete base/question reservation. This check
precedes requirement-row allocation, view indexes and the extra canonical assessment
digest work. Its finite labels, fixed keys, digest IDs and family enums fit that
conservative row reservation. Both APIs share existing input validation once; the
legacy API does not acquire the companion's stricter output limit. Oversize documents
fail closed; no known blocker, question or requirement is silently dropped.

Errors are `ProjectionError('Review projection unavailable.')`, raised outside
the exception handler so private validator exceptions are not retained as causes
or contexts. The producer stores no source document on an object and performs no
I/O. Neither structural matching nor a digest authenticates an issuer/source,
approves scope, establishes target support, proves closure, or grants execution.

## Requirements companion verification

`sidecar/tests/firewall_migration/test_requirements_projection.py` exercises the
actual synthetic v3 runtime. Initial RED ran the old API as the companion fallback:
**5 failed, 20 passed**, including missing collection behavior and row/digest bomb
seams proving that the old runtime lacked the new budget. It was not a missing-import
failure. New cases cover unchanged legacy views, all eight families, fixed labels,
opaque IDs, privacy canaries, false-only status, relational ownership/code/binding
tampering, all nine decision buckets, known-empty versus missing data, and bounds
before extra row/digest work. Socket connections are denied by the dedicated tests.
The unchanged legacy 50-test contract remains required alongside these tests.

```bash
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_requirements_projection.py
```

Coordinator companion verification: **1808 full feature/mock-FMC tests passed in
35.59s**, and the author's full run passed 1808 in 37.43s. Independent Python
review matched the freeze and passed all **80 legacy/companion tests**, with no
functional finding; narrow static security recheck found no new issue. Module-
filtered standard-library tracing passed 80 in 33.62s and executed **260/265 lines
(98.11%)**, without report files or branch/subprocess coverage claims.

The extended actual-producer fixture passed Chromium 151.0.7922.34 at 375px and
1280px: 41 requirements were UNVERIFIED and noninteractive; legacy absence was
Unknown/unlisted; a valid empty collection was Observed 0 without readiness or
absence proof. A valid 76-row collection showed 50 and disclosed 26 omitted.
Binding mismatch suppressed stale rows, scope edits labeled old rows PREVIOUS,
and answer/reimport/source-reset behavior remained correct. No horizontal
overflow, out-of-bounds controls, console/page errors or external requests were
recorded. Source/component/CSS/data digests matched before/after.

Evidence: `/tmp/migration-requirements-browser.LNW7dv/evidence.json`; the coordinator
read it, inspected cache/harness removal and found no matching process. Owned
browser/server closed; only synthetic projection/evidence files remain. This is
source-derived display verification, not App/native IPC, target support, AD
enforcement, a complete wizard, or security clearance.

## Verification

The new dedicated tests reuse synthetic v3 and typed-normalizer fixtures without
changing them. Initial runtime RED used a real `render_projection` function
returning `{}`: 32 tests failed on missing behavior, not on a missing import.
Tests cover exact bindings and all nine buckets, independent scope states, unique
counts and NAT6 paths, unknown counts, VIP-only/mixed/missing witnesses, typed
route/interface witnesses, recorded enum and relationship displays, fixed labels,
private canaries, requirements versus blockers, preallocation budgets, and stale
decision/digest bindings. Dedicated tests deny socket connection attempts.

```bash
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_review_projection.py
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration sidecar/src/ccie_sidecar/test_fmc.py
```

A subsequent security-review regression found that the older inventory classifier
omits `dnsfilter/profile`. A narrow producer-only correction now reuses the
inspection declaration-role catalog and derives its relevant roots from that
catalog, excluding policy paths. Five NEW DNS regressions produced actual runtime
RED (zero instead of one/null) before the correction, then GREEN alongside the
unchanged original 45 tests: 50 passed. Cases cover selected and excluded-but-
observed profiles, unresolved context, unknown relevant DNS tables, and isolation
from an unrelated VDOM. The regression file is
`sidecar/tests/firewall_migration/test_review_projection_dns_regression.py`.

### Coordinator verification

The coordinator's final full feature/mock-FMC run passed **1778 tests in 30.97s**;
the author independently recorded 1778 in 30.57s. Narrow static security recheck
confirmed the DNS correction with no introduced privacy/count issue. The initial
Python review matched the pre-DNS freeze and passed 45 targeted tests without a
functional finding; its missing-type-annotation concern was triaged as advisory,
not a runtime defect. No strict static-analyzer pass is claimed.

Module-filtered standard-library tracing of the final 50 dedicated tests passed
in 17.88s and executed **215/221 lines (97.29%)**. No report files were generated;
this is not branch or subprocess coverage.

### Synthetic producer-to-panels check

A separate fresh Chromium 151.0.7922.34 localhost fixture generated actual producer
JSON from existing synthetic v3 assessment/input fixtures. At 375px and 1280px,
document widths matched viewport widths, and all 25 measured controls/fieldsets
stayed within 16–359px and 16–1264px. The UI showed one observed policy, identity
as an unverified included dependency and inspection excluded. NAT selection
proposed only access policies and NAT, without injecting identity or mutating
source props. Keyboard answer binding, unknown, latest update/clear, a second
projected source's stale draft, and answered/reimport read-only cases passed.
Checked private canaries were absent from projection JSON and rendered text;
there were no console/page errors or external requests.

Evidence and synthetic binding hashes remain at
`/tmp/review-producer-browser.Dpt57wUh/evidence.json` and `input-hashes.json`.
Producer, both panels, CSS and generated JSON digests matched before/after. The
coordinator read those results, inspected retained files/cache absence and found
no matching fixture process. Owned server/browser closed; generated cache was
removed. This verifies synthetic helper-to-component shape/flow only, not the
product App, native IPC, persistent profile, complete wizard or security clearance.
