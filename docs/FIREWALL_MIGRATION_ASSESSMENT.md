# Protected source-assessment drafts

T05.6 adds one version-1 **analysis/UI draft** boundary in Python. It is not an effective firewall model, a target/compiled payload, execution admission, approval issuance, or a new core worker/control message kind. `models.py`, its public kinds/signatures/schema/limits, all assessors and existing tests are unchanged. There is no artifact/source-file I/O, artifact descriptor, invented artifact ID, persistence, worker wiring, UI, network access or native mutation API here. Import loads the fixed bundled schema, just as the core loads its bundled schema.

## Public APIs

```python
from ccie_sidecar.firewall_migration.assessment import (
    build_assessment, load_assessment, validate_assessment,
    canonical_assessment_bytes, assessment_digest, AssessmentError,
)

body = build_assessment(
    parsed, selected_scope=selected_context, scope=feature_scope,
    address_decisions=None, ipv6_decisions=None,
    service_decisions=None, schedule_decisions=None,
)
encoded = canonical_assessment_bytes(body)
digest = assessment_digest(body)

# Representation/internal-consistency validation only:
loaded = load_assessment(encoded, expected_source_sha256=parsed.sha256)

# Additional exact comparison against locally supplied protected original bytes:
compared = load_assessment(encoded, original_source=owned_parsed_source)
validate_assessment(body, original_source=owned_parsed_source)  # returns None
```

All body/byte results are protected data, not log records. `AssessmentError(ValueError)` always has exactly `Invalid source assessment.` and no retained codec/validator exception context. Do not log inputs, body repr, rejected payloads or traceback locals.

The producer checks actual original-byte SHA-256 and **reparses the original bytes**, ignoring caller-fabricated AST/header fields. It passes one resulting `ParsedConfig`, the same selected `SourceScope`, and the same frozen eight-feature scope to:

1. `assess_addresses`;
2. `assess_ipv6_addresses`;
3. **`assess_protocol_services`**, not the older transport-only helper;
4. `assess_schedules`.

Typed component decision containers remain separate and source-hash-bound. Their exact values, negative/unresolved answers, provenance and empty-versus-absent containers survive projection. Different component-specific unresolved-scope bindings remain explicit in their views; the producer does not silently manufacture one universal binding.

## Role and immutable non-executable declarations

The root is a closed object with `version: 1`, `kind: source_assessment`, source SHA/byte length/line count/header facts, selected context, frozen scope, inventory, four components, resources, issues and a reporting-only `blocked` Boolean.

The root, every component and every resource require:

```text
assessment_only = true
execution_admitted = false
effective_resolved = false
absolute_resolved = false
```

The schema rejects promotions, numeric substitutes for Booleans and extra properties. `blocked=False`, a nonempty resources array, a successful load or a digest **never means complete coverage, deployability, traffic equivalence or authorization**. Schedule declarations can retain explicit unresolved-clock questions; their effective/absolute flags stay false. Frozen source/revision/execution models remain separate gates; this role is not silently admitted as `resource_model`, `resource_body` or a core `source_snapshot` descriptor.

## Data minimization: exactly what is and is not included

The bundle is **not a flattened raw configuration/token/AST dump**. No raw source bytes, comment text, statement operand arrays, Python object repr or dataclass dump is serialized. Original source remains separately protected and is linked by SHA and spans.

Inventory includes every config/edit/statement/comment occurrence, including unknown and unselected tables/items and wrapper VDOM declarations. Tables/items are merged once by their existing source logical IDs; component views preserve differing dispositions, field/default accounting and scope provenance. Comments retain IDs/spans only. Explicit source-parent lineage and inclusive line/exclusive-byte spans support inventory navigation, not command execution.

Only these source grammar/name facts are copied as text:

- decoded config declared paths and full grammar paths;
- source/selected VDOM labels;
- `set`/`unset`/`append` **field names**, not their operands;
- names of selected/assessed recognized address/service/schedule objects, plus VDOM declaration labels;
- parsed version/build header facts.

Statement `verb` is a finite inventory classification (`set`, `unset`, `append`, `delete`, `rename`, `clone`, `select`, `purge`, `move`, otherwise `other`). Unknown verb text and non-field operands are withheld. `argument_count` preserves arity only. Field views reference the statement/table ID and keep disposition/provenance, not secret values.

Unknown, unselected and out-of-scope object keys are withheld as `key: null` with a digest of their exact decoded key. Recognized selected names and grammar paths remain private. **This is not a universal secret scrubber:** secrets can be embedded in names, paths, field labels, timezone labels or operator answers. The entire body still requires protected handling.

Actual value-bearing content is limited to finite typed assessment definitions and explicit typed answers: normalized IPv4/IPv6 prefixes/ranges, symbolic member labels/IDs, port ranges/clause identities, numeric IP/ICMP selectors, literal wall-clock/calendar data, activation/clock intent and source-bound operator choices. Unsupported identity/VPN/password/token operands and metadata/comment values stay only in the original source; they are not duplicated to support re-running a grammar view.

## Contents and cross-reference checks

`assessment.schema.json` defines bounded closed record variants. The runtime uses the existing exact-integer validator and fixed local composition of the frozen `scope`, `features`, `feature` definitions; it does not add a registry, remote reference resolver or user-chosen schema.

- **Source facts:** table paths/features, item key/digest/role, statement operation class/field name/arity, comment spans, original context and source-parent IDs. Wrapper declarations remain visible even where no assessor gives them a semantic item view. Unknown categories retain `feature=None` and pending accounting.
- **Component views:** all four table/item views, effective context, explicit/operator/unknown binding provenance, field source references, virtual unknown/operator fields and `omitted_defaults='unknown'`. No wire `converted` disposition or effective completeness is invented.
- **Decisions:** finite tagged address-type, protocol/source-port/transport-disable/zero/selector/ICMP6, schedule-context/day/time/end/group/clock-policy answers. Logical answer IDs bind source hash, component, item and answer. These are not artifacts or trusted human approvals.
- **Definitions:** finite prefix/range/address-group, port-service, IP/ICMP-selector/service-group and recurring/onetime/schedule-group variants. Symbolic membership is retained, never flattened. Source item IDs provide provenance; no external URL, filesystem path, credential container, CLI execution string or HTTP body is introduced.
- **Issues:** fixed codes, component/source IDs, spans, transport/clause index, selector/field identity, resolution-only state and occurrence ordinal. Every original diagnostic is preserved. Repeated identical diagnostics get distinct occurrence IDs rather than being silently deduplicated. Cycle-set iteration is sorted before projection, making producer issue ordering deterministic.

Each source clause has a stable logical clause ID based on source hash, item, transport and original clause index, including clauses which currently have a question and no active resource. Answer and resource clause IDs must match that identity; malformed/collapsed clause references reject.

Runtime checks include unique record IDs, bounded span ordering/containment, source-parent forest/depth/cycle checks, original context propagation, known-source ID/key-digest relations, table-feature/path consistency, complete component views, exact field-reference lineage, component binding provenance, fixed scope partitioning, answer target classes/explicit-field overrides where structurally observable, typed numeric/calendar/context bounds, resource-to-item/component/feature scope, group member/family references, active-resource graph cycles, issue references/IDs, and blocked summaries. Literal normalized prefixes/ranges and resource clause/calendar relations are checked without expanding them.

Some statement IDs and withheld-key IDs are intentionally opaque without the original. Their hash syntax, uniqueness and graph use can be checked, but their original operands cannot be recovered or authenticated. No-source loading does not prove that a source-level port/default/sentinel interpretation or a normalized selector was faithfully derived from the original. That distinction is deliberate, not filled by guessing or serializing unrelated secrets.

## Trust boundary: structure is not source authenticity

**Without `original_source`:** load/validate/canonicalization checks bounded representation and internal consistency only. Matching `expected_source_sha256` checks the claimed hash binding; it does not prove that projected facts/selectors came from bytes having that hash. A structurally valid changed prefix with the unchanged correct claimed source hash can still be a coherent read-only draft. A test explicitly demonstrates that fact.

**With `original_source`:** the caller must supply its owned protected original in memory. The boundary verifies that object's actual byte hash, reparses those bytes (never trusting its AST), verifies equality with the bundle source SHA, reconstructs the typed decision containers from the bundle, re-runs all four assessors with the bundle's exact selected context/scope/decisions, and compares the full minimized projection byte-for-byte under the canonical profile. Valid-looking selector/projection tampering is rejected. No omitted source text is copied into the returned body.

Even this additional comparison does **not** establish file ownership, human approval of answers/scope, appliance identity, export completeness/defaults or live target state. Future native integration must separately bind trusted operator-answer provenance and expected artifact/revision digests. Native admission must either reparse/compare its owned protected original or rely on authenticated native-owned producer provenance plus the protected artifact digest; a hash lookup alone or an untrusted bundle is insufficient. No implementation of those native admission/ownership/approval mechanisms is claimed here.

## JSON/canonical profile and fixed limits

Python alone produces bytes. The module directly reuses core private duplicate-key rejection, primitive/depth validation, exact-integer type checker and canonical-byte helper. There is **no change or extraction** in `models.py`, and no fake core kind used to obtain a larger limit.

The profile is exactly the established Python profile: sorted object keys, array order retained, `ensure_ascii=False`, separators `,`/`:`, `allow_nan=False`, UTF-8 and SHA-256. It is not an independent Rust/TypeScript serializer or a claim of a different universal canonical-JSON standard. Logical source IDs continue using the existing source-ID helper; this does not change the canonical bundle profile.

This role has a fixed **128 MiB / 134,217,728-byte** raw/canonical cap. It never uses the 64 KiB control-message limit or lets a body choose a limit/schema. The core control boundary remains 64 KiB; tests show drafts larger than 64 KiB load successfully while oversized controls still reject. There is no caller-supplied size/depth option.

Additional fixed schema/runtime ceilings include 2,000,000 total source facts, 100,000 inventory edits including wrapper entries, four components/views, up to 400,000 resource records, 8,000,000 issue records, source strings bounded by existing token/comment ceilings and at most the existing component answer/reference/field caps. The existing JSON primitive-tree depth cap is 32; source lineage respects parser nesting ceilings. The separate original source is still subject to its parser's absolute 256 MiB cap. There is no truncation.

Duplicate keys at any JSON nesting, nonfinite constants/overflow, malformed UTF-8, lone surrogates, oversize/deep input, nonnative/private Python objects, Boolean/float integer fields, unknown versions/kinds/fields and invalid relations reject with owned safe text. String byte length is preflight-counted before full UTF-8 encoding. Bundled schemas are fixed local resources, not user-supplied files.

The in-memory producer holds/reparses source and runs four assessors, creates a merged private draft, and canonicalizes it. Loading holds JSON plus validation indexes/canonical bytes; optional original comparison additionally reparses source, runs four assessors and builds a comparison draft. These can require substantially more memory than the input/cap. The caps are admission ceilings, **not memory guarantees or target-scale performance proof**. No benchmark or streaming claim has been made.

## Verification and remaining gates

New synthetic `test_assessment_payload.py` initially produced actual behavioral RED against empty APIs: **40 failed**, then **40 passed**. Expanded variant/geometry/privacy tests exposed **3 failed, 62 passed** (impossible line count, duplicate header evidence, unrelated credential duplication). Coordinator-required minimization replaced the operand-bearing prototype with the metadata-only inventory above. Additional typed-target/policy contradiction tests produced **5 failed, 73 passed** before fixes.

Final installed-environment results:

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_assessment_payload.py
78 passed
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_canonical_vectors.py
10 passed  # the unchanged nine byte-golden vectors plus anchor
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration
707 passed
```

Coverage includes all definition/answer variants, original-source comparison (including fabricated ASTs), both source families/unknown/unselected inventory, readonly promotions, stale decisions, scope/context/ID/span/field/group/clause tampering, valid-root duplicate keys, UTF-8/nonfinite/private-object rejection, privacy minimization, repeated diagnostics, calendar/DST partial declarations and >64-KiB drafts. All prior 629 tests and core/assessor code remain unchanged. No installs, app builds, live/device/network access, artifact publication, native writes, commits or subagents occurred during T05.6.

Remaining gates include complete material/default profiles, supported source semantics beyond the staged subsets, native source/artifact ownership and producer provenance, trusted operator answer/revision bindings, actual worker/UI orchestration, compiled/target role schemas and execution admission. This draft is not a substitute for any of them.

## Explicit semantic assessment v2 (bounded Python integration)

V1 remains closed at four components, with its existing APIs/defaults/schema/canonical bytes unchanged. V2 is an explicit `assessment_v2.py` boundary: exact integer `version=2`, the same `kind=source_assessment`, original four components followed by `networking` and `policies`. There is no implicit import, load, upgrade, downgrade or v2 default in `assessment.py`.

```python
from ccie_sidecar.firewall_migration.assessment_v2 import (
    build_assessment_v2, load_assessment_v2, validate_assessment_v2,
    canonical_assessment_v2_bytes, assessment_v2_digest, AssessmentError,
)

body = build_assessment_v2(
    owned_parsed_source, selected_scope=selected_context, scope=frozen_scope,
    address_decisions=None, ipv6_decisions=None, service_decisions=None,
    schedule_decisions=None, networking_decisions=None, policy_decisions=None,
)
raw = canonical_assessment_v2_bytes(body)
loaded = load_assessment_v2(raw, original_source=owned_parsed_source)
```

`networking_decisions` accepts only `NetworkDecisions`; `policy_decisions` accepts only `PolicyDecisions`. Each carries the exact source SHA and optional typed unscoped binding. Null versus an empty source-bound container is retained. Answer identities include the component; copying a networking answer into policies without its correct identity rejects. No new artifact IDs or approval claims exist.

The producer verifies/reparses owned original bytes, ignores fabricated AST/header metadata, and runs all six existing assessors with the same selected context and frozen feature scope. Original-four resource/decision/issue projections and strict geometry/relationship/canonical helpers are reused. `assessment_v2.schema.json` supplies the closed v2 root and new finite definitions; runtime composes its fixed local copy of unchanged v1 record definitions, extends names/views to six, and adds the two new definition variants and finite diagnostic codes. There is no user schema, universal IR or shared-assessor modification.

All inventory tables and semantic items have six ordered component views; VDOM declaration edits still have none. The original-four inventory visibility rule is preserved: network/policy edit keys and raw policy reference names are not exposed merely because the new assessors recorded them. Original v1 grammar/field/selected object/VDOM labels remain **protected**, not universally secret-free. No raw AST, statement operands, comments, unknown object names, private identity/NAT/inspection operands or unrelated user/VPN/password operands are copied into the new projection.

Network definitions contain only finite validated literal facts (physical/VLAN/zone/static-route kind, assigned context, mode/status, IP/netmask/prefix, VLAN, destination/gateway) and logical source references for parent/member/device. Global interface wrapper location is distinct from explicit `set vdom` assignment: networking may record a VDOM assignment while the policy locator retains the global namespace. That is not automatic cross-namespace resolution or effective forwarding semantics.

Policy definitions retain exact table/item identity, family and per-table source order, finite action/status/logging/negation facts, ordered repeated references as role/state/candidate IDs only, and known intent category/field labels only. No reference names or intent operands are emitted. Candidate state, namespace, context, deterministic candidate order and complete duplicate-key evidence are checked internally. A located reference is not resolved semantics. Policy source facts stay present **and blocked**; changing their view to normalized/pending, deleting a required recorded policy resource, or hiding duplicate candidate evidence rejects.

V2 adds reporting-only `blocked_features` to the root and each component. Lists are in frozen feature order and are subsets of `selected + approved_dependencies`; excluded dependencies are never silently selected. Networking distinguishes `interfaces_zones` from `static_routes`; policies attribute access-policy blockers and selected unresolved intent categories without admitting those semantics. An empty list does not establish coverage/readiness. Root/components/resources keep all four immutable readonly flags. A successful source-only draft is not compiler/target/traffic readiness.

Without an original, v2 load/canonicalization validates only representation/internal consistency, not source authenticity. A coherent changed literal can load with the same claimed source SHA. Optional `original_source` checks its actual byte hash, reparses it, reconstructs all six typed decision sets and requires full exact canonical reprojection; it does not trust caller ASTs or issue human approval. V1 limits/canonical profile/source geometry and private body cap remain in force; resources have a fixed six-component ceiling of 600,000, with no truncation, streaming or target-scale memory guarantee.

### Verification and freeze

Actual behavioral RED/GREEN sequence in the new tests only:

- Untouched v1 golden captured first: **3,105 bytes**, SHA-256 `7898213f7d58490528eb91bfe57da0866bfec4fac505d448dce439486bc01f96` for the synthetic empty blue-VDOM draft.
- Explicit v2 inputs: **1 failed, 1 passed** (v2 rejected), then GREEN.
- Six-component body: **1 failed, 2 passed** (actual v1 fallback returned version 1), then GREEN; not merely a missing-import failure.
- Actual isolated worker v2: **2 failed, 9 passed** (still emitted semantic v1 body), then GREEN after explicit dispatch.
- Forged pending-policy suppression: **1 failed, 48 passed**, then rejected.
- Nonobject inputs safe boundary: **1 failed, 66 passed**, then owned protocol error.
- Hidden duplicate policy-candidate evidence: **1 failed, 67 passed**, then rejected.

Production Python/schema and both new test files were explicitly frozen and announced source-ready **before** the aggregate run. No production/test edits followed that freeze.

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_assessment_v2.py sidecar/tests/firewall_migration/test_analysis_worker_v2.py
79 passed in 3.14s
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration sidecar/src/ccie_sidecar/test_fmc.py
1041 passed in 10.77s
```

The stable full result is the frozen 962-test baseline plus 79 new tests. Existing v1/schema/assessor/core tests were not edited. No install/network/device/real-source/commit/app-build operation occurred. Separate native-controller work is not claimed here. The native encrypted container already admits the generic `source_assessment`/`analysis_inputs` protected-byte roles with `format_version=1`; **that is not semantic-body-v2 or publication authority**. Explicit native role/body-version admission before real publication/finish remains a future gate; this slice changes no native admission.

### Coordinator-approved review thaw and re-freeze

Independent review identified two no-original representation gaps: policy field accounting could be promoted while its enclosing policy stayed blocked, and a resource redirected to a VDOM scope-declaration edit leaked `KeyError` at its absent-view lookup. A bounded coordinator-approved thaw changed only `assessment_v2.py` and added `test_assessment_v2_review_regression.py`; original tests/v1/schema/shared assessors/wire/native stayed untouched.

Selected or unresolved policy table/item views now require blocked field accounting. The v2 projection explicitly marks unresolved policy fields blocked as well; the unchanged underlying policy assessor can leave those fields pending when no binding exists. Unselected and out-of-domain policy fields remain pending. Resource admission now rejects nonentry, nonexistent, wrong-kind and absent-view targets before indexing; no broad exception catch hides programmer/import failures.

The new tests exercise load/validate/canonical boundaries without original source, selected/unresolved table/item accounting, malformed targets, unselected/out-of-domain preservation, and original-source roundtrip positives. Actual initial behavioral RED was **9 failed, 1 passed** (six accepted promotions and three raw `KeyError` failures), not missing APIs. Expanded review tests contribute 17 tests. Explicit source/test re-freeze was announced before the following aggregate run; no subsequent production/test edits occurred.

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_assessment_v2_review_regression.py sidecar/tests/firewall_migration/test_assessment_v2.py sidecar/tests/firewall_migration/test_analysis_worker_v2.py
96 passed in 4.32s
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration sidecar/src/ccie_sidecar/test_fmc.py
1058 passed in 11.73s
```

The refrozen **1058** aggregate (962 baseline + 96 new v2/review tests) supersedes the earlier pre-review 1041 result. All prior source-only and future native-publication/compiler/target-readiness limitations still apply.
