# Offline service compiler candidates

`sidecar/src/ccie_sidecar/firewall_migration/compiler.py` adds the separate
`compile_service_objects(parsed, *, selected_scope, scope, decisions=None)` entrypoint.
`compile_ipv4_objects` and its output remain unchanged. Nothing is registered with
workers, native commands, storage, target adapters or UI. No schema/dependency changes.

## Admission and retained meaning

- Exact original bytes must match SHA-256 and are reparsed; caller AST edits confer no authority.
- Reuses `assess_protocol_services` and its typed transport/selector decision helpers.
  Only `service_objects` may be selected, with every other feature explicitly excluded
  and no approved dependencies. Stale decisions and mismatched unscoped bindings fail.
- The fingerprint binds source bytes, selected scope, exact selection, compiler/document
  profile and every field of the validated `ServiceDecisions`, including selector and
  disabled-transport decisions. This is a local draft fingerprint, not an approval.
- Candidate subset: explicit TCP/UDP singleton source **and** destination ports greater
  than zero. Each original `PortClause` remains one exact pair with transport, source
  item, clause index, field span and source/zero provenance. Two role-specific candidate
  bodies belong to that pair. No independent source/destination unions, cross-product,
  policy rule generation or traffic-equivalence claim.
- Operator-supplied source ports, intervals (including any-port intervals), zero and
  disabled-zero sentinels, enabled SCTP, IP protocol selectors, ICMP/ICMP6 and unknown
  protocols remain blocked. Missing decisions stay blocked. IP6 never becomes TCP.
- Any invalid/unsupported component blocks the **whole source service**. Valid typed
  components remain visible privately, but every body on that source is withheld.
  Original clause occurrences are also retained as typed operands, including invalid or
  unresolved operands as `None` rather than raw text; numeric selector occurrences retain
  bounded parsed values/spans. No secret/unknown operands, comment contents, AST or source
  bytes are retained in the draft. Disabled-transport provenance stays in typed resources.
- Direct groups are symbolic templates: a generated header name and ordered source/draft
  dependencies, no `objects` body containing invented target IDs. Missing, ambiguous,
  blocked or nested children block the parent transitively. No group flattening.

## Bounds, names and privacy

Before assessment/compiler component allocation, a conservative source-tree preflight
counts both role bodies per port token, possible group headers, member references and
retained bytes. It may reject a large excluded inventory rather than approximate or
truncate it. Existing record/name/byte/reference/issue caps also apply.

Names use an ASCII fixed prefix, source/destination/group role and a bounded digest of
compiler version, exact source identity, transport and clause index. All generated names
are collision checked together, including duplicate components within one service.
Collisions block their source and dependent parents; no merging, counters or reuse.
The record/source-to-component relationship provides the private reverse mapping.
This is a local naming policy, not certification of every Cisco release's naming rules.

Frozen, slotted, private dataclasses retain typed source records. Sensitive identities,
ports and components are omitted from repr. Body dictionaries are fresh copies. Drafts
are source-only/non-runnable with target verification, full-schema validation and approval
fixed false; records are never POST-ready. Group dependencies remain symbolic.

## Evidence boundary

Prior official research supplied for this slice (no new network calls):

- [Create multiple protocol port objects, API 1.17](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/create-multiple-protocol-port-object/)
  describes `ProtocolPortObject`, TCP/UDP and a port string; examples inconsistently use
  numeric `123` and string `25`. Candidate output deliberately uses decimal **strings**.
  This does not assert other forms are invalid or prove full-schema/API acceptance.
- [Create multiple access rules](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/create-multiple-access-rule/)
  places `ProtocolPortObject` references under both `sourcePorts.objects` and
  `destinationPorts.objects`. Role comes from reference placement, not a missing
  `sourcePort` object attribute. The private pair therefore retains both roles without
  blocking solely because there is no such attribute.
- [Create multiple port object groups](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/create-multiple-port-object-group/)
  uses `PortObjectGroup` with actual object IDs. Local group templates do not fake them.

Examples are not a complete schema, target acceptance test or semantic equivalence proof.
Ranges, zero, SCTP, nesting, source/destination Boolean combinations, rule splitting,
negation, logging effects and order remain future evidence gates. Explicit
`overridable: false` follows the existing compiler's deliberate local candidate policy,
not an inferred server default. Policy expansion, manifests, native artifacts, execution,
approvals, manager writes and protected IPC remain out of scope.

## Verification

All fixtures are inline synthetic data; tests deny socket calls. New tests exercise
exact paired clauses/no cross-pairs, TCP/UDP roles, whole-source/group blocking,
nontransport distinction, decision/source staleness and binding, conservative preflight,
privacy, immutable flags, name collisions and unchanged address API behavior.

Runtime RED included the old compiler rejecting the requested service path, then actual
new-entrypoint false admissions for operator source singletons and disabled zero sentinels;
both now fail closed.

### Review corrections and evidence

- Initial service tests: 29 passed; coordinator initial aggregate: 1701 passed in 25.97s.
- First review found selector occurrences missing from preflight budgets, lost typed
  components for repeated transport fields, and components reordered by transport rather
  than source field. NEW budget regression file reproduced 9 failures with 2 positive
  cases before the fix. Final first-fix targeted set: 74 passed (33 address + 29 service
  + 12 new regressions); coordinator aggregate: 1713 passed in 24.99s.
- Recheck found ordinary fields could still allocate assessment issues before compiler
  deduplication. NEW field-budget regression file reproduced 14 failures and 1 positive
  before the second correction. Preflight now conservatively charges every grammar node
  2048 bytes and projected issues (8 per node, 3 per clause, 2 per reference) before
  invoking the assessor. These are local conservative admission budgets, not a measured
  Python heap ceiling; large excluded inventories may be rejected.
- Author targeted second-fix set: 89 passed (prior 74 + 15 new cases).
- Coordinator final command: `sidecar/.venv/bin/python -m pytest -q
  sidecar/tests/firewall_migration sidecar/src/ccie_sidecar/test_fmc.py`:
  **1728 passed in 32.28s**, completed with exit 0. No exclusions.
- Original service/address tests and prior regression tests were not edited for review
  corrections. Blocked duplicate/mutated clauses remain typed and in source field order;
  bodies are still withheld. Generated names include field occurrence identity.
- Final compiler SHA-256:
  `541a9c9d0d210d19789ec9c88d99b5df52b8527ab7e069d95b266673b0468336`.
  New field-budget test SHA-256:
  `2070c4af46127d77e77c5e0830ab5e50d9305c0b6dea5a3c5f58b871b0a88ac4`.
- Final fresh independent Python recheck matched the frozen compiler hash, passed
  all 89 targeted tests, and found no concrete introduced failure in the four reviewed
  correction areas. Prior reviewers timed out at the API layer; timeout/settings/
  permissions were not changed. Static analyzers were not installed.
- Coordinator stdlib line tracing on those same 89 tests passed in 2.57s and executed
  571/585 executable compiler lines (97.61%). No report files were generated. This is
  line-only evidence, not branch, subprocess, target, or UI coverage.

No application builds or live target calls were required. The coordinator owns the
progress ledger and final review disposition; passing tests are not target certification.
