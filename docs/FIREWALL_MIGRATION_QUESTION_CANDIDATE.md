# T11 private question-answer candidate

`question_candidate.encode_candidate(original_source, assessment, analysis_inputs,
proposals)` is a pure, offline encoder. It accepts exact owned `bytes`, a v3
baseline assessment, its matching v3 analysis inputs, and a nonempty active list
of proposals. The result is an immutable, slots-only, repr-suppressed
`QuestionCandidate` with only `analysis_inputs_bytes` and their SHA-256 `sha256`.
It retains no source bytes, AST, assessment, or source objects.

## Boundary

Each proposal has exactly `sourceSha256`, `contextKey`, `assessmentDigest`,
`questionId`, and `choice`. All five values must be exact strings; all three
bindings and the question ID must match the baseline projection. Only unanswered,
non-reimport, candidate-free enum questions and exact offered choices are allowed.
Null clears, duplicate questions, history, relationships, freeform values,
already-answered overrides, scope edits, and caller-supplied owners/fields are
rejected. The parent folds latest/clear history before calling this encoder.

The original hash is checked before parsing. The owned bytes are freshly parsed,
then public `validate_assessment_v3(..., original_source=parsed)` reprojects all
nine components. Public `render_projection` validates and matches the baseline's
context, scope, all nine decision buckets, and proposal bindings. No second
semantic validator or parser is introduced.

## Supported mappings

Every record owner comes exclusively from the validated question's `source_id`.
Existing typed decisions and `_bucket` construct closed records and source-answer
IDs; the encoder does not mint those IDs itself.

| Question code | Answer type | Additional answer fields |
| --- | --- | --- |
| `missing_nat_mode` | `missing_mode` | `field_name`, `value`, `question_id` |
| `missing_identity_value` | `missing_identity_value` | `field_name`, `value`, `question_id` |
| `directory_product_attestation` | `directory_attestation` | `value`, `question_id` |
| `missing_material_control` | `missing_control` | `field_code`, `value`, `question_id` |

Canonical helper category precedence is authoritative. Existing records retain
all contents and IDs and remain an unchanged ordered subsequence. New answers
append within their helper category in baseline-question order, independent of
client batch order. This permits insertion before an existing directory
attestation without altering it. `None` and present empty decision buckets remain
distinct; only affected buckets are reconstructed. Unaffected buckets, scope,
context, and old control records are preserved.

The existing public canonical-input helper produces private canonical bytes.
The original is reassessed with all nine typed decision sets, publicly validated
against its source, and projected again. Every proposed question must now be
answered. Assessment-only flags stay true; source coverage, effective resolution,
absolute resolution, target binding/equivalence/protection, requirement resolution,
and execution admission remain false/unverified. Source blockers may decrease.
An `active_directory` attestation is an unverified operator literal, not AD proof;
an offered `unknown` answer does not establish target or runtime resolution.

## Bounds and private handling

Before source hashing/parsing, validation, or canonical copies:

- Exact source bytes are capped at `min(fortios.MAX_SOURCE_BYTES, 16 MiB)`.
- Active batches contain 1–1,024 proposals.
- Existing projection budgeting is reused for each private input: conservative
  16 MiB charge, 250,000 nodes, and maximum traversal depth 32.
- The existing projection ceiling of 1,024 questions is enforced before validators.

Candidate controls receive the same conservative private budget before canonical
encoding; encoded output is additionally capped at 16 MiB. Existing projection
output bounds remain in force. These are deliberately conservative in-process
limits, not a replacement for the frozen parser's own limits.

Canonical candidate bytes are **private control data** and can legitimately carry
source context labels. Never put them in UI, logs, argv, environment variables,
or plaintext staging. Repr and public errors contain no private values. Public
failures raise the fixed owned `CandidateError` outside raw exception handlers,
with neither a private cause nor a private exception context. Do not capture
traceback locals. This is not secure Python heap erasure.

Python types are not capabilities. A candidate is not an authenticated native
artifact, approval, job, execution request, or execution admission. This module
performs no I/O, publication, native wiring, or scope-selection edits.

## Verification and freeze

Only the encoder, its new dedicated test file, and this document are owned by T11.
Existing helpers, schemas, UI, worker, native code, and existing tests are frozen.

The actual runtime RED used an importable wrong-valued encoder that returned
unchanged baseline controls: the new missing identity answer was absent while
the old directory attestation remained. GREEN uses typed category insertion and
preserves the old attestation's literal and ID. The regression also demonstrates
that naive old-record-prefix plus end-append is rejected by the existing public
canonical control validator.

Dedicated synthetic tests cover all four mappings through canonical controls and
public reassessment/projection, deterministic batch ordering, scope/control/empty
bucket preservation, original-source versus modified-AST forgery, stale bindings,
closed proposal types, already-answered overrides, relationships/reimport,
unverified unknown/AD behavior, immutable private output, pre-helper budgets,
output limits, and fixed exception chains.

Run from the repository root:

```sh
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_question_candidate.py
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration sidecar/src/ccie_sidecar/test_fmc.py
```

No dependency installation, network activity, real-data use, app/native build,
commit, or delegated agent was part of the implementation owner's work. Their
in-thread self-review is not independent review evidence.

## Coordinator verification

The coordinator independently ran the frozen full feature/mock-FMC aggregate:
**1844 passed in 48.20s**. A separate Python reviewer passed all **36 dedicated
tests** and found no blocking functional defect; a separate static security review
found no confirmed issue in source reprojection, binding, closed mappings, bounds,
private output or error handling. The coordinator checked the encoder and test
SHA-256 values against the reported freeze. No strict static-analyzer or full-App
claim follows.

Module-filtered standard-library tracing of the 36 tests passed in 32.54s and
executed **103/111 lines (92.79%)**. This is line-only evidence, with no branch or
subprocess coverage or generated report files.

The next verification step is a test-only protected native analysis-input
roundtrip. It must not be confused with production publication, a new transport,
App/IPC wiring, native approval or target execution. Existing security and
integration gates remain unchanged.
