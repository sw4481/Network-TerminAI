# T07.1 offline NAT source slice

## Scope and API

```python
from ccie_sidecar.firewall_migration.nat import (
    assess_nat, NatDecisions, MissingModeDecision,
    FlowTuple, conditional_destination_rewrite,
)
result = assess_nat(parsed, selected_scope=selected_scope, scope=scope, decisions=None)
```

The exact signature is `assess_nat(parsed: ParsedConfig, *, selected_scope: SourceScope, scope: dict, decisions: NatDecisions | None = None) -> NatAssessment`.

This is the independent **source declaration** substep of Plan T07, not completion of T07. Only parser-produced ASTs are supported. It reuses existing `_inputs`, `_inventory`, `_identity`, `_scope_mutations`, scope/feature validation, identities, field accounting and issues without editing them. There is no serializer, closed-body v1/v2 extension, worker integration, target operation or effective NAT evaluator. `assessment_only=True` and `effective_resolved=False` are fixed, non-init fields on assessment/resources; mode effective resolution is also fixed false.

All original tables/items/source bytes remain available. Selected and explicitly approved dependency `nat` activate the slice; exclusion emits no active resources and marks NAT inventory not selected. Exact-case source/effective scopes, table/item IDs and table-local edit order are separate, without numeric sorting, cross-table merging or global/VDOM fallback. Unscoped exports need an explicit binding; no root VDOM is guessed.

## Mode evidence and bounded answers

Only the exact `system settings` table in the exact selected/bound context supplies `central-nat` and `ngfw-mode` facts. Both explicit fields survive, including duplicate/conflicting valid facts. Direct single-value `set` fields are distinguished from mutations, nested edits, repeated tables and repeated fields. No last-wins interpretation occurs. Other fields remain protected original accounting, not a new free-form payload.

- Explicit `ngfw-mode profile-based` plus `central-nat enable|disable` produces only `declared_mode='central'|'policy'`. It never resolves effective behavior or defaults.
- `policy-based` records the constraint `fortios_7_4_3_policy_based_implies_central`, with `mode_release_applicability_unresolved`. It does not apply that release's implication unconditionally to an unknown source release. Explicit central disable additionally records `contradictory_mode_facts`; no precedence is guessed.
- A central rule's presence does not infer a mode. A version header does not certify a default profile. Absent settings never creates a synthetic settings table, table ID or source witness. Missing-settings issues attach only to actual selected NAT tables.

`NatDecisions(source_sha256, unscoped_binding=None, missing_modes=())` delegates exact-string SHA/binding validation to existing `SourceDecisions`/`_inputs`. Each `MissingModeDecision(table_id, field_name, value)` answers only one absent direct field in a unique actual settings table of the selected effective scope. Field choices are `central-nat` (`enable|disable`) and `ngfw-mode` (`profile-based|policy-based`). The source SHA, table ID and field bind the answer; virtual field accounting has operator provenance. Explicit fields (including malformed/mutated ones), stale hashes, spoofed hashes, unknown/other-context IDs, duplicate answers, repeated/nested/mutated settings cannot be overridden. There is no arbitrary default-value or release-certification answer.

## Literal VIP declarations and deliberately limited references

A declaration-complete `firewall vip` requires explicit:

- `type static-nat`;
- exactly one nonzero literal IPv4 `extip` and exactly one nonzero literal IPv4 `mappedip`;
- exactly one nonempty symbolic `extintf` name, not builtin `any`;
- `portforward disable`, with no additional port/protocol fields; or `portforward enable` plus explicit `protocol tcp|udp` and single ASCII-decimal `extport`/`mappedport` values 1–65535.

Missing fields stay unknown, with fixed-code questions and virtual unknown accounting; reimport/source evidence is needed. They never become ANY, interface addresses or guessed defaults. Unsupported explicit fields, filters, service selectors, load balancing, IPv6/NAT46/NAT64, reverse-source-NAT fields, zero/interface-bound external addresses, ranges, unknown protocols and malformed ports block literal completion. Original operands remain in the original protected AST/accounting; unsupported operands are not copied into new free-form evidence records. This slice deliberately has no administrative-field exception.

Interface references carry exact names and same-domain interface inventory candidate IDs with `located|missing|ambiguous`, never resolved objects. No zone fallback, interface-address lookup, implicit builtin or dependency admission occurs. Globally wrapped interfaces are not borrowed based on a guessed VDOM assignment; a future integrated networking resolver must supply reviewed assignment semantics. Missing/ambiguous references and effective-mode/dependency/default/target uncertainty do **not** erase an otherwise complete literal VIP declaration. `declaration_complete` is a source-subset label, not applicability, effective readiness or target certification. `omitted_defaults` remains unknown even on an inventory item labeled normalized.

VIP groups preserve ordered symbolic VIP/group references, including cycles, but are always visibly unsupported: no group flattening or claim of resolved membership. Pools and central SNAT maps retain ordered limited source resources and unsupported blockers, with no pool allocator or effective SNAT engine. Explicit single `set nat disable` on a central map is retained as `source_translation='none'`; it is not absent and is not described as exempt from processing. Its remaining predicates/order/semantics remain unsupported. Empty unsupported tables, repeated tables, duplicate names, mutations, nested configuration and out-of-scope/excluded declarations remain inventoried/accounted.

## Conditional tuple check, not full packet evaluation

`conditional_destination_rewrite(vip: NatResource, packet: FlowTuple) -> FlowTuple | None` demonstrates only literal destination transformation **conditional on separately established applicability/interface matching**. Example, independently specified in tests:

```text
tcp 192.0.2.10:53000 -> 198.51.100.20:8443
 becomes
 tcp 192.0.2.10:53000 -> 10.0.0.20:443
```

Port forwarding requires exact literal protocol/destination-port matching. Source address, source port and protocol stay unchanged. Address-only forwarding-disable declarations preserve destination port conditionally. `None` means no demonstrated rewrite, never permit/deny. This is not a routing, security-policy, interface, overlap, hairpin, reverse-flow or effective-order evaluator. No reverse or bidirectional target rule is generated. Typed local dataclasses are not an untrusted persisted/wire-payload admission API.

## Evidence versus assumptions

The following public evidence and article findings were supplied by the coordinator, who reported independently reading the actual articles. This implementation did not make additional web, device, manager or traffic calls. The literal subset and conditional fixture are the approved bounded implementation contract, not an assertion of full release coverage.

- [FortiGate 7.4.3 central SNAT](https://docs.fortinet.com/document/fortigate/7.4.3/administration-guide/421028/central-snat): central enabled bypasses IPv4 policy NAT; policy-based NGFW assumes central NAT implicitly; central rules are top-down first-match after security policy. `nat disable` means no source translation, not an ignored rule. Only limited facts/constraints are recorded here; these stages are not executed.
- [FortiGate 7.4.3 static virtual IPs](https://docs.fortinet.com/document/fortigate/7.4.3/administration-guide/510402/static-virtual-ips): VIPs represent DNAT and can be policy destination references. `extip 0.0.0.0` with non-any external interface uses that interface's address; it is **not literal zero or ANY**. That form remains blocked here.
- [FortiGate 7.6.4 VIP CLI](https://docs.fortinet.com/document/fortigate/7.6.4/cli-reference/939799654/config-firewall-vip): release-specific grammar/display defaults are not a generic default profile or source/header certification.
- [Cisco FMC 7.6 NAT](https://www.cisco.com/c/en/us/td/docs/security/secure-firewall/management-center/device-config/760/management-center-device-config-76/network-policies-nat.html): comparative manual/auto NAT and direction evidence only. No target release, rule ordering, direction mapping or API body is certified.

Release/default applicability, complete material defaults, effective policy/route/interface dependencies, overlaps, exemptions/order, pool allocation, target direction/capacity and live parity remain later T07/integration/lab work. No support-matrix gate is waived.

## Privacy, ceilings and coordinator seams

All source-bearing dataclass fields suppress repr, including source, names, operands, hashes, decisions, IDs and tuples. Explicit attribute access and traceback locals remain private. Issues/errors expose owned fixed codes, opaque source IDs and spans, not raw operands or vendor parser error excerpts. There is no free-form question payload or output logger.

Shared parser/inventory limits still apply. Extra fixed caps are 100,000 issues, 100,000 generated missing-field records, 100,000 decisions (including binding) and 500,000 reference operands plus candidate edges. Checks precede the next issue/virtual-field/reference extension; overflow raises owned `NormalizationError('assessment_limit')`, never truncates. Numeric conversion bounds significant decimal length before `int`; no address/port expansion occurs. Small monkeypatched ceilings test limits without mass allocation. No scale benchmark is claimed.

Coordinator-owned integration seams intentionally remain unchanged:

1. Existing policy `dstaddr` lookup does not search VIP/VIP-group NAT namespaces. This slice does not silently change that lookup or claim policy-to-VIP resolution.
2. Existing discovery NAT counts omit embedded policy NAT fields and `system settings`. Zero discovered NAT is **not** proof of no NAT behavior.
3. Closed body v1/v2 schemas, assessors, workers and native/runtime paths stay unchanged. A later reviewed multicomponent version must integrate these facts once, rather than extending closed bodies piecemeal.
4. Full source/runtime verification remains blocked and was not retried, rephrased or replaced. This offline work does not resolve that gate.

## Verification and freeze

Only new `nat.py`, `test_normalize_nat.py` and this document are owned. No existing source/test/schema, native, UI or runtime file was edited. No subagents, dependency installs, builds, real configuration, real traffic/device/manager calls, commits or pushes occurred.

- Initial behavioral RED against an importable empty assessment stub: **1 failed**, because the complete literal resource disappeared, not because a module/API was missing.
- First implementation GREEN: **1 passed**.
- Expanded boundaries: **1 failed, 53 passed**, exposing acceptance of a missing-mode answer on a nested-edit settings table. Rejecting that target and blocking nested settings semantics fixed it.
- Final dedicated suite: **62 passed in 0.18s**. Source/tests were explicitly frozen before review handoff and aggregate validation; no later production/test edit occurred.
- Post-freeze aggregate feature plus existing mocked FMC suite: **1120 passed in 11.70s**.

Commands used the already-installed interpreter:

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_normalize_nat.py
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration sidecar/src/ccie_sidecar/test_fmc.py
```

These are synthetic source-fact/conditional-tuple and mocked compatibility checks, not measured branch coverage, independent main review, live FortiOS validation, runtime/IPC verification, target acceptance or a traffic certificate. Freeze is a handoff state, not a claim that coordinator review has happened.
