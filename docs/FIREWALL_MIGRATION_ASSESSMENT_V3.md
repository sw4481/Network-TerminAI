# Offline semantic source assessment v3

## Boundary

This is an explicit, protected, **read-only source draft**, not a target compiler,
full source-coverage report, effective-semantics proof, authenticity assertion,
approval, or execution capability. Known private addresses are sensitive; this
body must remain protected. It is not described as secret-free.

Semantic `source_assessment.version = 3` and `analysis_inputs.version = 3` are
separate from generic protected-artifact format version **1**. FWA1 framing,
control-envelope version **1**, artifact roles and transport caps are unchanged.
This work does not enable protected application IPC. Native body admission and
native actual-worker aggregate verification belong to the coordinator separately.

## Explicit API

Module: `ccie_sidecar.firewall_migration.assessment_v3`.

- `build_assessment_v3(parsed, *, selected_scope, scope, address_decisions=None,
  ipv6_decisions=None, service_decisions=None, schedule_decisions=None,
  networking_decisions=None, policy_decisions=None, nat_decisions=None,
  identity_decisions=None, inspection_decisions=None)`
- `load_assessment_v3(raw_json, *, expected_source_sha256=None, original_source=None)`
- `validate_assessment_v3(document, *, expected_source_sha256=None, original_source=None)`
- `canonical_assessment_v3_bytes(document)`
- `assessment_v3_digest(document)`

`parsed` and optional `original_source` follow the existing helpers' owned
`ParsedConfig` contract. The implementation verifies its original byte hash and
**reparses the original bytes**; caller-supplied AST nodes and metadata are not
trusted. No arbitrary user schema, decision dictionary, projector registry, or
caller-selected limit is accepted by the builder.

The existing v1/v2 helpers and schemas are not changed or silently upgraded.
Their loaders continue to reject v3 claims and the three new root keys. Their
canonical output remains on the existing explicit entry points. Default worker
behavior stays v1; only exact input version 3 selects the new body.

## Serialized root contract

The root has exactly these keys, with no extras:

```text
version kind source_sha256 source_byte_length source_line_count source_metadata
selected_context scope assessment_only effective_resolved absolute_resolved
execution_admitted inventory components resources issues blocked blocked_features
source_coverage_complete questions requirements
```

This is exactly the v2 key set plus `source_coverage_complete`, `questions`, and
`requirements`. `kind` is `source_assessment`, `version` is the exact integer 3,
and `source_coverage_complete` is the constant boolean **false**.

Nine components appear in this fixed order:

1. `ipv4_addresses`
2. `ipv6_addresses`
3. `protocol_services`
4. `schedules`
5. `networking`
6. `policies`
7. `nat`
8. `identity`
9. `inspection`

The six-component v2 inventory views and records stay unchanged. The new slices
own finite, closed table/field containers inside their component records and
closed definitions in `resources`; they do not change the six inventory views.
Components own ordered issue/question/requirement ID lists. New diagnostics,
questions, requirements, fields, references and decision answers have closed
schemas, finite codes/enums and source/component-bound IDs. New resources retain
source table, scope, source order and bounded span witnesses, not source labels.

The module composes the fixed local v3 schema with a deep copy of the existing
v2 definitions, following the existing v2 composition pattern. It never mutates
the v1/v2 schema objects or accepts a schema supplied by the caller.

All common assessment-only/read-only flags remain fixed. Identity target binding
and inspection effective-protection/target-equivalence flags are fixed false.
`declaration_complete` and inspection `explicit_facts_complete` concern only
bounded source declarations: neither makes effective or target semantics ready.
Identity nonblocking diagnostics do not become component blockers. Per-feature
blockers are restricted to selected features plus explicitly approved
dependencies; no excluded feature is automatically selected.

## Allowlist projections

All nine frozen assessors receive the same selected context and feature scope.
Only explicit projectors cross the serialization boundary; there is no generic
dataclass dump or AST-value walker for the new slices.

- **NAT:** known mode enums and provenance, bounded literal VIP addresses/ports,
  declaration order/completeness, blocked field accounting and reference IDs /
  candidate IDs. `NatAssessment.source`, declaration names and reference names
  are not serialized. Mode answers apply only to absent fields of the exact
  settings table. No reverse/bidirectional rewrite rule is inferred.
- **Identity:** owned enum facts, field-presence accounting, reference roles and
  candidate IDs, question choices and destination requirement codes. DNs,
  reference labels, endpoints and credentials are omitted. Directory-product
  attestation is explicitly `OPERATOR`, not directory/AD verification. Directory
  membership, search authentication and user-IP acquisition stay unverified or
  not established as supplied by the owned assessor.
- **Inspection:** owned known controls, the assessor's release-qualified leaf
  enum, provenance, reference roles/namespaces/candidate IDs and questions /
  requirements. Profile labels, certificates and unknown operands are omitted.
  Unsupported proxy/local-in policies retain presence, source policy IDs and
  unresolved requirements, including empty and action-only declarations; their
  unsupported operands are not promoted into supported references or facts.

## Typed decisions and wire input

`analysis_inputs` version 3 retains exactly the same six root keys as v1/v2:
`version`, `kind`, `source_sha256`, `selected_context`, `scope`, and
`component_decisions`. The last object has exactly the nine component keys above.
The old six decision bucket formats are unchanged. Only v3 adds three buckets:

| Component | Actual owned decision classes | New closed answer tags |
| --- | --- | --- |
| NAT | `NatDecisions`, `MissingModeDecision` | `missing_mode` |
| Identity | `IdentityDecisions`, `MissingValueDecision`, `RelationshipDecision`, `DirectoryAttestation` | `missing_identity_value`, `identity_relationship`, `directory_attestation` |
| Inspection | `InspectionDecisions`, `MissingInspectionValue` | `missing_control` |

Each also supports a source-bound `unscoped_binding` equal to the selected scope;
new-component bindings must have an owned unscoped table witness. Answer records
retain the existing `source_sha256` / `answers` bucket and `id` / `item_id` /
`answer` record structure. For NAT missing modes, `item_id` identifies the
settings **table**, not an edit. Nonbinding new answers additionally carry the
source/component/question-bound `question_id`. Only finite tagged answers are
accepted; explicit fields cannot be overridden and labels cannot be retargeted
through an answer. Original owned identity relationship question IDs are adapted
to bounded wire IDs, then reconstructed as the exact owned typed question kind.

Use existing `analysis_protocol.canonical_analysis_inputs` and
`load_analysis_inputs` for the fixed input boundary. Input admission alone cannot
prove that an answer applies to the source: the one-shot worker reparses the
owned original and applies all nine typed decisions. Stale, unknown, unused,
wrong-kind, explicit-override and nonexistent-question answers fail rather than
silently affecting a different declaration.

## Validation and limits

Without an owned original, loading validates **structural and internal relational
consistency only**: closed schemas, ordered components, the unchanged v2
projection, source geometry, parent/table IDs, scopes, source order, bounded
candidate namespaces/order/states, field accounting, fixed flags, question-answer
links, active-feature blockers, and mandatory policy/resource/requirement
representation. It is not source authentication or approval. A coherent changed
literal can still be an internally consistent representation.

With the owned original, validation reparses it, reconstructs every typed decision,
reruns **all nine** assessors and requires exact canonical projection equality.
This detects source-relative changes to even otherwise well-formed literals,
mode facts, relationships, spans, questions, diagnostics and requirements.

- Fixed JSON depth: **32**.
- Fixed input/body canonical UTF-8 byte cap: **128 MiB**.
- Exact escaped UTF-8 size is charged before canonical allocation or projection
  copies, including control characters, quotes and backslashes.
- Existing source inventory caps: **2,000,000** records, **100,000** edit items.
- Each new slice: at most **100,000** resources and decisions, and **500,000**
  reference/candidate edges. Generated-question and requirement limits retain the
  underlying assessors' bounds.
- Identity issues plus questions: **100,000**; requirements/accounting:
  **1,000,000**. Inspection combined issues/questions/requirements: **100,000**;
  facts **100,000**, accounting **1,000,000**. NAT keeps its separate **100,000**
  issue and generated-field bounds in addition to the source-accounting bound.
- Duplicate JSON keys, nonfinite values, inexact integer versions, malformed
  lookups and invalid UTF-8 are rejected through owned fixed errors. Raw body,
  source, codec/validator excerpts and traceback locals are not error payloads.

## Runnable checks

The two new test files contain synthetic configurations only:

```sh
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_assessment_v3.py sidecar/tests/firewall_migration/test_analysis_worker_v3.py
```

They capture the initial behavioral RED, pre-edit empty-source v1/v2 golden byte
lengths/digests, nine-component/root contracts, full synthetic NAT + identity +
inspection privacy, typed answers, operator-not-verified AD attestation, identity
subtypes and nonblocking summaries, direct/group inspection, unsupported policy
presence, scope/dependency isolation, unused/override/stale answers, relational
tampering, original-source reprojection, exact JSON budgets, and the actual
installed isolated FWA1 worker's version-3 body, hashes, EOF and safe failures.
Existing tests are not modified. Native actual-worker aggregate verification is
not claimed by these Python tests.
