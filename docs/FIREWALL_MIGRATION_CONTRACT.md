# Firewall Migration Contract Foundation

**Version 1 core model/protocol contract frozen after independent review and verified corrections; offline G1 design freeze accepted for component implementation.** Offline representations only, not a worker, authority/execution API, compiler-payload admission or target/platform certification. Python remains the full model validator; native/UI receive-side bindings must be implemented/tested before those runtime interfaces are wired. Byte-handoff parity is separately bounded in `FIREWALL_MIGRATION_PARITY.md`; protected-storage design is in `FIREWALL_MIGRATION_THREAT_MODEL.md`. G0 reuse evidence is in `FIREWALL_MIGRATION_SUPPORT.md`.

## Public boundary

`ccie_sidecar.firewall_migration.models` exports:

- `load_document(kind, raw_json) -> dict`: accepts UTF-8 `bytes` or Python `str`, strictly decodes exactly one JSON document and validates it. Duplicate keys at any nesting level, NaN/Infinity, overflow to infinity, malformed UTF-8, lone surrogates and oversized inputs fail closed.
- `validate_document(kind, document) -> None`: validates a previously decoded document without modifying it. Only native JSON-compatible dict/list/string/bool/int/finite-float/null values are accepted; no tuples, sets, non-string object keys or Python object coercion.
- `canonical_digest(document) -> str`: lowercase SHA-256 of deterministic JSON bytes described below. This is not document validation or approval issuance.
- `ContractError(ValueError)`: all public input rejections use exactly `Invalid contract document.` with no input values, field names, configuration, manager errors or tokens interpolated. Callers must not log rejected raw input or private exception context.

The public document kinds are `scope`, `conversion_review`, `execution_approval`, `worker_message`, `source_snapshot`, `source_item`, `review_question`, `finding`, `dependency_decision`, `reuse_decision`, `conversion_revision`, `execution_manifest`, and `supervisor_command`. All documents have exact integer `version: 1`; unknown kinds, versions, enums and properties are rejected. Definitions in `contracts.schema.json` are Draft 2020-12 reusable definitions: consumers select `#/$defs/<kind>`, not the unreferenced definitions document root. Validators must implement the additional boundary rules below; raw JSON Schema validation alone is insufficient.

## Scope

A `scope` has `kind: scope`, `selected`, `excluded`, and `approved_dependencies`. The arrays are unique feature IDs; each of the eight IDs must appear **exactly once across all three arrays**. Nothing is implicitly included. Scope state is not proof that an actual dependency was reviewed or that selected traffic is semantically closed.

| Stable ID | Selectable category |
|---|---|
| `network_objects` | Network objects and groups |
| `service_objects` | Service objects and groups |
| `interfaces_zones` | Interfaces, subinterfaces and zones |
| `static_routes` | Static routes |
| `access_policies` | Access-control policies/rules |
| `nat` | NAT |
| `identity` | AD identity bindings and prerequisites |
| `inspection` | Inspection-policy mappings |

An all-excluded scope is representable for review, **not executable**. Exclusion is never a request to delete target resources. Schedules, enabled state, logging and default actions are policy semantics, not new feature switches. Unsupported/unresolved item/field dispositions and dependency/reuse evidence references are represented below; exclusion does not mean either of these states. A category's not-present status must be grounded in the complete inventory artifact, not inferred from an empty selection. Field rationale and actual verified-existing semantics remain protected compiler/evidence artifacts, not unchecked inline prose.

## Distinct approval records

Both record kinds require opaque `approval_id`, `project_id`, `revision_id`, literal `decision: approved`, and `decided_at`. UTC wire times use `YYYY-MM-DDTHH:MM:SS[.ffffff]Z` (1–6 fractional digits when present), with calendar/time validity checked. No locale times or numeric offsets are accepted.

| Kind | Action | Binding |
|---|---|---|
| `conversion_review` | exactly `review_conversion` | `conversion_digest` only; target and manifest fields forbidden |
| `execution_approval` | exactly one of `stage`, `prepare_target`, `assign`, `deploy`, `cleanup` | `manifest_digest` and exact `target`; conversion-only fields forbidden |

Each digest is exactly 64 lowercase hexadecimal characters. `target` requires `mode` (`cdfmc` or `on_prem_fmc`), opaque `manager_id`, `tenant_id`, `domain_id`, and 1–128 unique opaque `device_ids`. No origin URLs, endpoint paths, arbitrary HTTP bodies, credentials or credential references are accepted here. These are identity tokens, not discovered evidence. Discovery must later bind them to approved manager origins and actual domain/device relationships; no sentinel tenant semantics or manager defaults are established here.

Approval records describe immutable historical decisions, not mutable authorization flags. A conversion review cannot be read as execution approval, and stage approval cannot authorize assign/deploy. **A schema-valid approval is not trusted approval.** An untrusted caller can construct one: only a future trusted backend can issue/store decisions, authenticate the decision source, verify exact digests/target/action, invalidate changed bindings and admit a mutation. These functions return ordinary dictionaries, not immutable storage or capabilities. Persistence and comparison against backend-owned historical records remain unimplemented.

## Worker message representations

`worker_message` selects a worker-to-supervisor envelope. Its `kind` is the message kind, not the string `worker_message`. Every message requires:

`version`, `kind`, `project_id`, `revision_id`, `run_id`, `attempt`, `generation`, `sequence`, `payload`.

IDs use only ASCII letters/digits/underscore/hyphen, length 1–128. `attempt` and `generation` are exact integers 1–2,147,483,647; `sequence` is an exact integer 0–2,147,483,647. Booleans and floats such as `1.0` are not integers at this boundary, even though ordinary JSON Schema integer validation may accept integral floats. Identity fields are mandatory; validity does not prove identity matches an active run. Supervisors must later compare every field against the owned process and enforce monotonic sequence/generation, stale-attempt rejection and permitted transitions.

Each kind has exactly the following payload fields; no free-form diagnostics/configuration payload exists:

| Message kind | Payload |
|---|---|
| `ready` | empty object |
| `progress` | integer `completed`, `total` in 0–2,147,483,647; completed ≤ total |
| `question` | opaque `question_id` |
| `artifact_ready` | opaque `artifact_id`, `sha256`, integer `byte_length` in 0–268,435,456 |
| `operation_intent` | opaque `operation_id`, one `action` (stage/prepare_target/assign/deploy/cleanup), `manifest_digest`, opaque `approval_id`, exact `target` |
| `operation_result` | opaque `operation_id`, `outcome` (confirmed/failed/unknown), `receipt_digest` |
| `manager_task` | opaque `operation_id`, opaque `task_id` |
| `completed` | `result_digest` |
| `error` | `code` (invalid_contract/cancelled/operation_failed/reconciliation_required) |
| `cancel_ack` | empty object |

Artifact IDs are logical opaque IDs, **not paths**; no file access occurs. The 256 MiB artifact-length field ceiling does not implement artifact ownership, protection, transfer or storage admission. Question/result/receipt hashes and references do not establish existence, integrity or authority without backend lookup. `unknown` represents an uncertain outcome, not permission to retry. `completed` and `cancel_ack` are reports, not proof of deployment or rollback.

These are deliberately narrow references to future reviewed artifacts/operations, not resource compilers or raw manager requests. T01.2 specifies supervisor commands and acknowledgement ordering below; **no worker, mutation admission or stateful enforcement is implemented**. No standalone module entry point or shared sidecar dispatch is added.

## T01.2 source and review records

All added document kinds are closed, version 1, and reject unknown fields. Detailed schemas are in the shared definitions document; the following cross-field checks are part of the public Python boundary, not optional JSON Schema behavior.

| Public kind | Bound representation |
|---|---|
| `source_snapshot` | Opaque snapshot ID; original `source_text` artifact/hash/exact byte length; explicit or unknown FortiOS version/build; full/partial/unknown export and completeness; VDOM IDs; global-inventory presence and protected `source_inventory` artifact. A full-text export is **not** an assertion of complete effective defaults. |
| `source_item` | Stable snapshot/item/table IDs, hashed original edit key, global/VDOM context, inclusive one-based line span, selectable feature or null for unsupported categories, item disposition, secret flag, per-field dispositions/default provenance, source references and protected `source_semantics`. No source text, raw keys, names, comments or secret values are placed in the wire metadata. |
| `review_question` | Required source references/features, unresolved/answered/blocked state, answer type single_choice/multiple_choice/boolean/integer/reference, and hash-bound options/answer artifacts. Choice types require options; nonchoice types forbid options; only answered state carries an answer reference. None is an approval type. |
| `finding` | Required source references/features, fixed code, severity info/warning/blocking, state open/resolved, and resolution evidence only when resolved. Fixed codes: parse_incomplete, missing_reference, unsupported_semantics, unknown_default, dependency_unresolved, target_incompatible, semantic_difference. |
| `dependency_decision` | Required source references, different dependent/dependency feature IDs, include/reuse_required/exclude_dependent/unresolved resolution and protected rationale reference. This is a logical source-side decision, never concrete destination reuse metadata. |
| `reuse_decision` | Exact target, logical requirement ID, feature/source provenance and concrete existing resource metadata: stable reference/resource IDs, fixed resource type, manager/domain IDs, observed content hash, owned/reused claim and binding evidence reference. Manager/domain must match its target. This belongs **only in execution binding**, never the source-only conversion digest. |

Item/field dispositions are `converted`, `irrelevant`, `excluded`, `unresolved`, `unsupported`. Material defaults are `explicit`, `version_documented`, or `unknown`. A converted field cannot have unknown default provenance; documented defaults and irrelevant/excluded fields require rationale/evidence references. A converted item cannot conceal unresolved/unsupported material fields or an unknown feature. Per-item field IDs are unique; flagged secret fields require the item secret flag. Global items have null VDOM IDs and VDOM items require a VDOM ID; line start must not exceed end. These are bookkeeping checks, not proof that a parser inventoried every byte/material behavior or that an alleged documented default is correct.

Every artifact descriptor has exact integer `version: 1`, fixed `format`, opaque owned `artifact_id`, lowercase SHA-256 and bounded exact integer `byte_length`. Each role admits only its format: source_text, source_inventory, source_semantics, question_options, semantic_answers, resource_model, resource_body, capability_evidence, precondition_evidence, binding_evidence, readback_spec, or execution_manifest. The descriptor does not open a file, verify AEAD/ownership/content, or make an arbitrary payload executable. In particular, resource_body is a **future reviewed role-specific compiler representation, not a raw URL/HTTP request/parameter dictionary**. Its actual field semantics and typed answer/option contents remain unresolved T04–T08 work and must fail execution admission until separately specified and validated.

## T01.2 canonical semantic preimages

`conversion_revision` is the whole immutable conversion preimage: project/revision IDs, parent digest or null, compiler version, source snapshot ID/digest and exact source SHA-256, chosen VDOM, source item IDs, explicit three-state `scope`, blocked/reviewable state, questions/findings/dependency decisions/logical requirements, and protected semantic_answers/resource_model artifacts. There are no target IDs, reused target resources, credentials, approvals, wall-clock timestamps or self-digest field. The review record binds `canonical_digest(conversion_revision)`.

Nested source references must name that exact snapshot and an inventoried source item ID. Record IDs are unique within their collections; duplicate feature-dependency pairs reject. Explicitly approved dependency categories must be reachable from a selected feature through matching include edges; a disconnected dependency-only cycle cannot authorize scope. Reachable feature cycles remain representable. Include requires both features active, and exclude_dependent cannot leave its dependent active. Reuse-required dependencies need logical existing-equivalent requirements, not guessed concrete resources. Logical requirements concern an active feature or a specifically required reused dependency; requirement types are existing_equivalent, identity_enforcement, inspection_mapping, target_capacity, forwarding.

Reviewable requires nonempty active scope, no unanswered/blocked questions affecting active features, no open blocking findings affecting active features, and no unresolved dependencies affecting retained features. Unselected unrelated limitations remain accounted for without falsely blocking an independent objects-only job. A valid blocked conversion is useful review state, **never executable**. These checks cannot establish full traffic-semantic closure or truthful completeness of external inventory artifacts.

`execution_manifest` is the whole target-bound preimage: the exact embedded conversion and recomputed matching `conversion_digest`, exact target, capability/precondition/binding evidence references, concrete reuse decisions and an ordered operation array. Embedding freezes the source preimage rather than silently changing it while resolving a target. The execution approval binds `canonical_digest(execution_manifest)`. Changing target IDs, capabilities, preconditions, reused mappings, operation intent or order changes that digest; target-only changes leave the embedded conversion digest unchanged. Changing source/model/answers/scope/compiler changes the conversion digest and therefore its manifests. Both native and Ansible must later consume this exact manifest; neither may make independent semantic binding decisions.

Reuse IDs and existing reference IDs are unique. Each concrete reuse must match the manifest's exact target and a logical requirement with the same feature; existing-equivalent requirements need resolution. Orchestration tags assignment/deployment are forbidden as existing resource types, both in standalone reuse decisions and nested manifests; they cannot satisfy logical existing-equivalent requirements. Resource manager/domain metadata must match the declared target. Multiple references to the same underlying `(manager_id, domain_id, resource_type, resource_id)` are allowed only when every alias agrees on ownership and observed content hash. Conflicting hashes or owned/reused labels reject the whole manifest regardless of alias order, so an owned alias cannot permit cleanup of a reused resource. Consistent aliases remain supported. Actual origin/tenant/device ownership, evidence freshness, observed equality and licenses are future target admission checks, not established by internally consistent metadata claims.

## Ordered operation representations and approval effects

Each operation requires stable `operation_id`, fixed action/verb/resource_type/effect, active feature, nonempty source references, explicit predecessor IDs, resource identity, desired intent reference, preconditions and readback specification. IDs are unique; dependencies must already occur earlier in the array, rejecting forward references/self-dependencies/cycles. Each source reference belongs to the embedded conversion, and every planned write is restricted to selected or explicitly included dependency features.

| Action | Effect | Verbs and structural resource boundary |
|---|---|---|
| `stage` | manager_staging | create/update of network_object, service_object, zone, access_policy, access_rule, nat_rule, inspection_policy |
| `prepare_target` | target_preparation | create/update of interface, static_route, identity_binding |
| `assign` | assignment | assign with resource_type assignment and closed `{kind: target}` |
| `deploy` | deployment | deploy with resource_type deployment and closed `{kind: target}` |
| `cleanup` | owned_cleanup | delete of specific nonassignment/nondeployment resources; never a resource claimed reused |

This matrix classifies **approval effects**, not certified FMC capabilities/URLs or vendor network semantics. Feature/resource compatibility is fixed: network_object→network_objects, service_object→service_objects, interface/zone→interfaces_zones, static_route→static_routes, access_policy/access_rule→access_policies, nat_rule→nat, identity_binding→identity, inspection_policy→inspection; assignment provenance is access_policies/inspection and deployment provenance is an active feature. Vendor adapters must fail unsupported combinations even if their structural tag is representable.

New resources use closed `{kind: logical, logical_id}` identities. Only create introduces one; creation IDs cannot be reused, and subsequent update/delete references must explicitly depend on their earlier matching-type creator. Existing resources use closed `{kind: existing, reference_id}` and resolve to manifest-bound concrete metadata, never names or free-form paths. Assign/deploy use only `{kind: target}`: it means the manifest's exact manager/domain/device scope and **cannot carry an alternate target, credentials, endpoint or body**. It cannot stand in for a specific resource during create/update/delete/preparation/cleanup. No pre-existing FMC deployment task/resource is invented.

All nondelete operations require a versioned/hash-bound desired intent artifact (including association/deployment intent); delete carries null desired content and requires its concrete observed hash/preconditions/readback. Preconditions/readback/binding descriptors are mandatory even though their future content validation is not implemented. Owned/reused labels and references are claims, not evidence of backend ownership. Cleanup still requires actual owned/unreferenced proof; no authorization arises from setting ownership=owned. A deployment can expand dependencies or encounter unrelated pending changes: this schema **does not guarantee deployment isolation**. T15 must independently recheck exact expanded scope, concurrent changes, async tasks and action-specific approval immediately before submission.

A manifest may describe multiple separately approved phases. One execute command/approval authorizes at most its single exact action; matching the full manifest digest does not authorize the other phases. Prior phase dependencies require verified durable receipts, not silently skipped array entries.

## Supervisor commands and required durable protocol

`supervisor_command` uses exactly the same project/revision/run/attempt/generation/sequence identity fields and exact-integer bounds as worker messages; direction-specific sequences are separate. Its closed kinds/payloads are:

| Kind | Required payload |
|---|---|
| `analyze` | Complete bounded `source_snapshot` metadata (original data stays in owned artifacts) |
| `execute` | `manifest_digest`, matching-hash execution_manifest `manifest_ref`, `approval_id`, one exact `action`, exact `target` |
| `cancel` | empty object |
| `intent_ack` | `operation_id`, `manifest_digest`, `intent_sequence`, SHA-256 `intent_digest`, `durable_record_id`, decision allow/deny/reconcile |
| `receipt_ack` | `operation_id`, `manifest_digest`, `result_sequence`, `receipt_digest`, `durable_record_id`, decision allow/deny/reconcile |

An ACK is never a Boolean. Its envelope binds the exact run/attempt/generation and command sequence; its payload binds the operation/manifest and relevant worker sequence. `intent_digest` is the hash of the complete validated canonical worker operation_intent frame, including action/target/approval identity. `durable_record_id` refers to a backend-owned committed record, not a transferable token or proof supplied by the worker. Shape validation cannot attest to a commit, verify an absent intent/receipt, compare an artifact's actual target to the command, or issue allow decisions.

The following state/order rules are **specification for T03/T12–T15, not implemented by these validators**:

1. Bind every incoming frame/command to the owned process and exact persisted identity. Require strictly increasing, nonrepeated sequences independently in each direction, beginning at zero; the worker first emits ready. Reject stale attempts/generations, cross-run ACKs, unknown operations and replayed transitions. A new attempt/generation never erases earlier uncertain operations.
2. Accept one initial analyze or action-specific execute after ready. Analysis emits only progress/questions/artifacts/completed/error/cancel acknowledgement, never manager intent/task/result. Execute must read and verify the owned manifest artifact, exact canonical bytes/hash, target, semantic payload schemas, scope/capability evidence and trusted historical action approval before any manager mutation. An unresolved semantic question pauses/blocks execution; changed answers require a new conversion/review/binding, not a hidden in-run edit.
3. Permit at most **one outstanding mutation**. Before issuing a manager request, emit operation_intent, then wait. The supervisor rechecks identity, action/target, preconditions/ownership and dependency receipts and commits the intent before it may emit matching intent_ack=allow. Deny prevents submission; reconcile prevents submission/retry pending reconciliation. Consume a matching allow once for that exact intent; a differently sequenced or changed intent needs a new durable decision. Timeout/lost ACK is not permission to submit.
4. After submission, track manager_task to terminal state and verify required readback. HTTP acceptance/202 alone is not confirmed completion. Publish the hash-bound result/receipt, including uncertainty, as operation_result. The supervisor verifies and durably checkpoints it **before** receipt_ack. Only a matching receipt_ack=allow for a confirmed verified terminal result permits the next operation. Deny stops; reconcile requires reconciliation, not a blind replay. An absent receipt ACK never permits the next mutation.
5. Any interrupted intent without a verified durable terminal receipt is outcome-unknown, including process death after server acceptance but before receipt persistence. Startup and standalone Ansible recovery must reconcile it before retry or further affected mutations. No exactly-once HTTP guarantee or automatic redeploy is implied.
6. Cancel stops future work, not accepted server requests. Cancel_ack cannot erase an intent/result or imply rollback. Completed requires all authorized operations accounted for with durable receipts, no uncertain intent or live manager task, and no blocked dependencies. Reused resources are never cleanup candidates merely because a run failed; owned cleanup needs its own exact action approval and current proof.

The schema does not supply runtime credentials/configuration. Any later private ephemeral configuration channel remains a separate reviewed boundary; no secrets enter these persisted model/event/command documents.

## Bounds and canonical digest profile

- Every control document, worker frame and supervisor frame is at most **65,536 UTF-8 bytes**, excluding a transport delimiter. Only the public artifact document kinds `conversion_revision` and `execution_manifest` have a fixed **134,217,728-byte (128 MiB)** ceiling. They are owned artifacts, never inline wire frames. Execute commands carry manifest artifact IDs/hashes, not model bodies. The loader/validator select the ceiling by their explicit `kind` argument, **never by a nested claimed kind**. A worker/control input cannot upgrade its ceiling by claiming to be a manifest. Loading bounds original bytes including whitespace; validation/digesting bound compact bytes. Oversized inputs reject, never truncate. No NDJSON framing or transport is implemented.
- `canonical_digest` has no explicit kind argument: only a top-level native dictionary with exactly one of those two artifact-kind markers selects the fixed larger hashing ceiling. It still does not validate a document or upgrade any loader/transport limit. All other JSON values retain the original 64 KiB hashing limit. No caller-supplied unlimited cap or new public API is added.
- Source-item IDs and model operation/review arrays are bounded at **131,072 entries**; source references/dependencies at 128 per record, fields at 256 per source item, and devices/VDOMs at 128. The total byte cap still applies. These are hard admission ceilings, **not a performance/support claim** for 10k policies/50k objects or arbitrary compiler expansion. Larger inputs/expansions must block or use a separately reviewed future paged format, never silently drop entries.
- The current JSON loader/validator materializes trees and serialization copies; 128 MiB JSON can consume substantially more memory, and validation of large arrays can be costly. No streaming validation, aggregate resident-memory budget, cancellation, process resource limit or scale certification is implemented. Isolated-worker resource accounting remains required. The 256 MiB ordinary artifact-reference ceiling is metadata only, not permission to parse a 256 MiB manifest.
- A JSON tree is at most **32 nested edges** from its root. Cycles, deeper nesting, invalid Unicode and non-JSON values reject. This is a per-document bound, not an aggregate queue/storage limit.
- Deterministic bytes use sorted object keys, no ASCII escaping, no insignificant whitespace, finite numbers only, array order preserved, then UTF-8 encoding. No Unicode normalization or automatic field removal occurs. Known vector: `{"a":1,"b":2}` → `43258cff783fe7036d8a43033f830adfc60ec037382473548ac742b888292777`.
- This is the explicit Python JSON serialization profile, **not RFC 8785/JCS**. `1` and `1.0` have distinct encodings; signed float zero is preserved. **Python is the sole canonical-byte producer. Rust/TypeScript must hash the exact supplied canonical UTF-8 bytes, not independently reserialize floats, Unicode keys or parsed documents.** Consumers must verify bytes belong to the expected validated/versioned artifact and must not substitute a different canonicalizer. T01.3 must add/verify the byte-handoff vectors; no cross-language parity is claimed here.
- `conversion_revision` and `execution_manifest` below are the exact version-1 digest preimages: call `canonical_digest` on the whole validated document, without a self-referential digest field. Their closed schemas contain no wall-clock timestamps. Source bytes/model/answers/scope/provenance and target evidence are retained as explicit fields or hash-bound references. Metadata and approval timestamps are separate records. The helper never guesses volatile fields or verifies absent artifact contents; only the embedded conversion digest is directly recomputed by manifest validation.

## Tests and remaining G1 work

Run from the repository root with the existing environment:

```sh
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_contracts.py
```

`sidecar/tests/firewall_migration/fixtures/contracts.json` and `fixtures/models_protocol.json` contain synthetic accepted/rejected document vectors with `id`, public `kind`, `valid`, and `document`. They are reusable inputs for future Rust/TypeScript adapters, **not cross-language parity evidence**. The second file includes all added public model kinds, an exact embedded-conversion digest example, and durable ACK cases. Placeholder artifact hashes/IDs describe metadata only; they do not claim actual existing artifacts or verified payloads. Run all feature checks with `sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration`. Raw duplicate-key/invalid-UTF-8/nonfinite input checks and digest vectors are additionally exercised through Python public APIs.

Independent core model/protocol review, all three reproduced review corrections, threat/native artifact policy review and canonical-byte handoff checks are now complete. This closes the **offline contract/design freeze**, permitting independent parser and storage-library implementation; it does not certify a wired native/UI receiver, full cross-language schema validation or runtime authority. The shared schema is authoritative; typed receive-side checks/negative fixtures remain mandatory in T03/T11 before exposure. Exact field/resource payload semantics that depend on T04–T08 remain versioned artifacts and are **not admitted for execution** merely because references validate. Trusted compiler/target admission must validate role-specific contents, semantic closure, ownership and capabilities or fail closed. Later gates cover persistence, worker lifecycle/stateful acknowledgements, discovery/execution, native/Ansible parity and authorized lab/platform evidence. No manager access or execution is authorized by this foundation.

## T01.1 evidence — 2026-12-02

The implementation was new functionality, not a claim to reproduce a pre-existing converter bug. The implementer reported these executed test-first stages using the command above:

| Stage | RED | GREEN |
|---|---|---|
| Scope/load/digest behavioral assertions against temporary API stubs | 26 failed | 26 passed |
| Approval records and worker envelopes | 12 failed, 68 passed | 80 passed |
| Trailing-newline identifier/digest boundary | 3 failed, 92 passed | 95 passed |
| Shared accepted/rejected fixtures | — | 107 passed in 0.20s |

Initial missing-package collection failure was recorded but was not treated as the behavioral RED evidence. The coordinator did not reconstruct earlier RED states after implementation; these stage outcomes are implementer evidence.

**Coordinator verification:**

- `sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_contracts.py sidecar/src/ccie_sidecar/test_fmc.py` → **115 passed in 0.19s** (107 contract + 8 mocked FMC regression tests).
- Stdlib `trace.Trace` around the contract pytest run → **107 passed in 1.01s**, **98% executable-line coverage over 88 executable lines** in `models.py`. This is line coverage, not branch or cross-language coverage. Only this module's counts were reported. `coverage.py` was unavailable; nothing was installed. Reports used `TemporaryDirectory` and were removed automatically.
- Independent code review: no material findings. Security review proposed unknown envelope-field acceptance; the coordinator's exact reproduction instead raised `ContractError`, consistent with schema line 95's `additionalProperties: false`. Reviewer rechecked and withdrew the finding. No production patch was made for a non-reproducing issue.
- No app build/output, manager call, dependency install, commit, push or release. No GUI, full-app Rust/frontend build, full Python suite, Windows/Linux runtime, conversion equivalence or live identity evidence is claimed by these checks.

## T01.2 evidence — 2026-12-02

The existing 107 T01.1 tests were not changed. New behavioral tests live only in `test_models_protocol.py` and exercise the same three public APIs. Executed test-first stages:

| Stage | RED | GREEN |
|---|---|---|
| Added public source/model/manifest/command kinds | 24 failed, 105 passed (`--tb=no`) | 132 passed after added bound/cleanup checks |
| Explicit dependency decisions and logical reuse requirements | 1 failed, 133 passed | 134 passed |
| Target-scoped assignment/deployment and hash-bound desired intent | 4 failed, 144 passed | 148 passed |
| Reject invented existing deployment resources; retain scope/provenance/effect gates | 1 failed, 155 passed | 156 passed |

New-slice command: `sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_models_protocol.py` (RED reruns used `--tb=no` or `--tb=short` for concise failure evidence). Final combined command: `sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration` → **263 passed in 0.47s** (107 unchanged + 156 new). Includes artifact documents larger than 64 KiB, controls denied that larger limit, and source/model/ACK synthetic fixtures. This is not a 128 MiB/large-network performance test, cross-language parity, real artifact-content admission or stateful/crash protocol verification.

T01.2 adds no public functions or dependencies. Only the owned Python/schema/contract document changed and new feature-local tests/fixtures were added. No manager access, parser/storage/worker/executor implementation, app builds, installs, commits or pushes occurred. Independent expanded-contract review and T01.3 canonical-byte parity follow under coordinator control; no G1 completion is claimed.

### T01.2 verified review corrections

New `test_contract_review_regressions.py` reproduces orchestration-resource reuse, disconnected dependency cycles, and conflicting aliases of existing resource ownership/content. It also preserves reachable feature cycles, consistent aliases and target-only assignment/deployment. The original 107/156 test files and canonical serialization algorithm were unchanged; no canonical fixtures were added or regenerated.

- RED: `sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_contract_review_regressions.py --tb=short` → **9 failed, 5 passed in 0.17s**, with real accepted-invalid-document failures.
- GREEN: `sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_contract_review_regressions.py` → **14 passed in 0.12s**.
- Full stable feature checks reported by implementer: `sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration` → **287 passed in 0.48s**, including concurrently added parity checks.
- Coordinator post-fix verification: feature folder plus existing mocked FMC tests → **295 passed in 0.63s**. Stdlib trace run: **287 passed in 5.32s**, **96% executable-line coverage over246 lines** in models.py; temporary reports removed. This is not branch coverage.
- Both reviewers rechecked the original findings and confirmed resolution. Main had reproduced orchestration reuse, disconnected-cycle admission and conflicting cleanup aliases before sending fixes; new14-test suite supplied genuine RED9failed/5passed→GREEN14.
- Coordinator separately verified TypeScript9 and Rust1 byte-handoff tests. Rust used an owned offline temporary harness with cached direct dependencies; its44MiB target/harness was inspected, removed and absence verified. No pre-existing build output changed. No full-app/native-Ansible/platform or manager/ownership-admission claim follows from these tests.
