# Static address source assessment

T05.1 implements a pure in-memory **assessment of source declarations**, not effective-policy normalization, Cisco payload generation, a compiler, or execution admission. The frozen models/protocol and FortiOS parser are unchanged. No normalized artifact files, artifact IDs, serializer, payload schema or storage authority are introduced. A future source-normalized payload must receive its own role-specific schema, admission and review before any compiler consumes persisted/untrusted data.

## API

```python
from ccie_sidecar.firewall_migration.normalize import (
    assess_addresses, SourceScope, SourceDecisions, TypeDecision,
)

result = assess_addresses(
    parsed,                          # parser-produced ParsedConfig only
    selected_scope=SourceScope('vdom', 'blue'),
    scope=feature_selection_document, # frozen version-1 eight-feature scope
    decisions=None,
)
```

`SourceScope('global')` selects explicit global declarations. `SourceScope('vdom', exact_name)` selects exactly that VDOM. The selected context is required. Global and VDOM namespaces are never merged implicitly, and no name-based fallback searches other scopes. Unwrapped source stays `unresolved` until an explicit source-hash-bound binding is supplied. Binding applies to the source's unscoped declarations, not an inferred root VDOM:

```python
answers = SourceDecisions(parsed.sha256, unscoped_binding=SourceScope('vdom', 'blue'))
```

An omitted address `type` remains blocked with `unknown_address_type`; version headers are not default evidence. After assessment exposes an item's logical `item_id`, an operator may explicitly answer the missing type:

```python
answers = SourceDecisions(
    parsed.sha256,
    address_types=(TypeDecision(item_id, 'ipmask'),),
)
```

Only `ipmask` or `iprange` answers are admitted, only for missing types in IPv4 `firewall address` entries. Answers cannot override explicit source types, address unknown item IDs, repeat item IDs or survive a source-hash change. Scope-binding and type answers may be supplied together. The result retains the answer object and operator provenance; no trusted-UI authorization is implied. These are local typed assessment inputs, not a wire answer-artifact format.

The frozen scope validator requires all eight features exactly once across `selected`, `excluded`, `approved_dependencies`. `network_objects` is active only when explicitly selected or explicitly included as a dependency. Exclusion emits **no active address resources**, without deleting source inventory. The assessment retains all three selection lists. It does not validate traffic-semantic dependency closure or approve dependency decisions.

## Accounting and identities

`AddressAssessment` retains the original `ParsedConfig`, selected context, immutable feature selection, supplied decisions, ordered tables/items/resources/issues, `blocked`, and constant `assessment_only=True`.

- `TableInventory` retains the full config node, hierarchical path, feature category where recognized, original/effective context, binding provenance and non-edit field/child-config accounting. Global/VDOM wrappers remain represented. Unknown table paths have `feature=None`, not a fabricated supported category.
- `InventoryItem` retains each non-wrapper edit separately, its exact-case key, full AST node/spans, table identity, original/effective context, field accounting, item disposition and `omitted_defaults='unknown'`. Duplicate names are never overwritten. Top-level/non-table statements remain available in the retained complete source tree; ambiguous root/wrapper mutations also get issues.
- `FieldAccounting` retains the original node, field name, disposition and provenance. Source spans and original IP/mask/member values are available through that node. An operator type answer has `node=None`, `provenance='operator'`. Comments/blank lines remain in the parser's loss-aware source/tree, not invented semantic fields.
- Item dispositions distinguish `normalized`, `blocked`, `pending`, `not_selected`, `out_of_scope`, `unresolved_scope`. Field dispositions distinguish `normalized`, `blocked`, `pending`, `retained_metadata`. These are local assessment labels, **not frozen `source_item` wire dispositions**; no DTO emission or converted disposition is asserted.
- Logical table/item IDs are deterministic SHA-256 over source hash, original scope, config path, structural tokens and byte span. A resource uses its originating item's logical ID. These identify declarations within one source snapshot, not artifacts or files; a source reimport changes the IDs and invalidates answers.

Known feature routing inventories address/address6/group tables as network objects; service tables as services; interfaces/zones, static routes, common policy/NAT tables, `user` identity tables and inspection profile families under their respective frozen categories. Other tables stay inventoryable with their exact paths and unknown category. This is a locator, not complete FortiOS feature recognition or proof that an unrecognized table is irrelevant.

## Supported declarations

Only direct entries of exact `firewall address` and `firewall addrgrp` tables in the selected/bound context are assessed into resources.

- IPv4 `type ipmask`: explicit `subnet <IPv4> <dotted-netmask>`. The mask is parsed as an IPv4 address and checked for contiguous leading ones; hostmask/wildcard forms and prefix-length shorthand are rejected rather than accepted through `ipaddress`'s permissive mask syntax. `0.0.0.0` is the valid `/0` netmask. Canonical network prefixes clear host bits while the original IP, mask and span remain in field accounting.
- IPv4 `type iprange`: explicit, single IPv4 `start-ip` and `end-ip`, ordered inclusively. The result stores endpoints; it never enumerates addresses.
- Address groups: explicit nonempty `set member` declarations become ordered symbolic exact-case references. Forward and nested references resolve within the selected IPv4 address/group namespace. IPv6 names do not shadow or resolve IPv4 members. There is no eager flattening, implicit `any`, builtin-name substitution or DNS lookup.
- `comment`, `uuid`, `color` are explicitly retained administrative metadata, not target fields. Duplicate fields are conservatively blocked, including repeated metadata; no last-wins snapshot evaluation occurs.

Every other field or non-`set` mutation in a selected supported entry blocks that item. Material repeated fields, `unset`/`append`/`rename`/`clone`/`delete`, nested unknown configuration and incompatible fields are not silently evaluated. Direct mutations in an address/group table block declarations throughout that same selected scope/table path, including repeated table blocks. Root/wrapper mutations conservatively block candidate addresses in the assessment because their snapshot/scope effects are not established.

Duplicate IPv4 address/group names, ambiguous/missing references and builtin names without declarations produce blocking issues. Invalid children also block dependent groups. Iterative leaf elimination detects groups participating in or depending on cycles; `cyclic_group_dependency` deliberately does not claim every reported group lies directly on a cycle. Reverse-edge propagation invalidates dependents without recursion or member expansion.

IPv6, FQDN, dynamic, exclusion and other address forms remain inventoried and unresolved/blocked when selected. Services and all other categories remain pending; they are not compiled or evaluated by this function. A valid static declaration can appear in `resources` alongside blocked declarations: this is explicitly **partial assessment output**, never a whole-category readiness certificate. `blocked` reports known selected-address/scope blockers only; `False` does not establish complete source semantics or readiness of any other selected category.

Omitted defaults remain unknown even on normalized declarations. The source-only representation does not establish the effective behavior of absent exclusion/routing/association flags or other omitted vendor defaults. Symbolic members are not a proof of effective group membership. The missing address-type answer is the only implemented per-field default decision; later normalization must explicitly resolve every material omitted default before compiling effective resources. No version-derived defaults are guessed.

## Safety and ceilings

Fixed caps: 100,000 inventoried non-wrapper edits, 1,000,000 field-accounting records, 500,000 selected symbolic member references, 2,000,000 visited AST nodes. Group walks are iterative and do not flatten; input is also subject to the parser's fixed source/token/statement/depth ceilings. These are admission ceilings, not benchmarked target-scale throughput or memory claims. Counting bounds fail with owned `NormalizationError('assessment_limit')`; no truncation occurs.

Malformed API inputs/decisions and stale source bindings fail with fixed owned error codes. Invalid source declaration values produce fixed-code `Issue` records with logical identity and source span, never raw-value messages. Validator/`ipaddress` errors are not exposed. Source-bearing dataclass fields suppress repr; all original AST data, raw names/values, hashes and identities remain protected information. Callers must not log inputs, explicit attributes or traceback locals. Only parser-produced AST objects are supported; this is not validation of attacker-constructed AST dataclasses or an untrusted normalized payload.

## Verification and remaining work

New synthetic tests in `sidecar/tests/firewall_migration/test_normalize_addresses.py`:

- Initial behavioral RED against the temporary empty assessment stub: **42 failed** (wrong/missing results and missing expected errors), not an import failure.
- Initial implementation: **42 passed**.
- Additional namespace/wrapper safety RED: **4 failed, 44 passed**; corrected IPv4/IPv6 namespace separation and root/wrapper mutation accounting.
- Final dedicated file: **48 passed**.
- Whole feature folder: **375 passed** using `sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration`.

Existing parser tests (29 + 11), contract tests, schemas and previous documentation were not edited. No dependency installation, app build, live access, DNS or network request occurred.

Remaining T05 work includes service definitions/groups, IPv6 and other address forms, schedules and their defaults, fuller reference namespaces, effective-default/version evidence, complete feature categorization and durable normalized payload admission. NAT, policies, target payloads and traffic equivalence are outside this component. No runtime, manager write, deployment or cross-language compatibility claim follows from these tests.

## T05.2 service assessment addendum

This section updates only the earlier T05.1 service-pending statement for the narrow transport declaration slice described below. It does not complete all services or T05.

### API and source grammar

`services.assess_services(parsed, *, selected_scope, scope, decisions=None) -> ServiceAssessment` consumes the same parser-produced AST, `SourceScope`, and frozen eight-feature selection document as the address assessor. It reuses the existing whole-source inventory/accounting/identity helpers and iterative symbolic group resolver. The only change to `normalize.py` is extraction of its existing root/wrapper mutation traversal into a helper used by both assessors; address behavior and all 48 address tests are unchanged.

Only exact `firewall service custom` and `firewall service group` tables in the selected or explicitly bound context are assessed. Excluded `service_objects` emits no active service resources; explicitly approved dependency selection is retained and honored. All source tables/items, including address and unsupported tables, remain inventoryable. There is no global/VDOM fallback or implicit binding of unscoped exports.

The supported protocol is the explicit single value `TCP/UDP/SCTP`, or a source-bound operator answer for an omitted protocol. Each `tcp-portrange`, `udp-portrange`, `sctp-portrange` token is parsed as:

```text
destination[-destination_end][:source[-source_end]]
```

Both ranges are closed numeric ranges within 0–65535, with ASCII decimal digits, ordered endpoints and no extra separators/signs/fractions. Destination:source ordering is grounded in the Fortinet Community example recorded in SUPPORT's **Source-service grammar evidence**; no further web research was performed. Leading zeros are numerical, while exact source tokens remain available in field accounting. Union clauses retain original order without sorting, merging, address enumeration, evaluation or DNS. A destination-only clause leaves source ports unresolved; omission is never silently interpreted as any.

`ServiceResource` is either a source `service` or symbolic `group`. A service contains TCP, UDP and SCTP `TransportSpec`s in that fixed order; original field order remains in item accounting. Enabled transports retain ordered `PortClause`s with destination/source `PortRange`, zero-based original clause index, source field span, and explicit/operator provenance. A resolved disabled transport is present as `enabled=False`, `provenance='operator'`, not silently omitted. A group retains ordered exact-case `MemberReference`s and no flattened transports. Forward/nested groups, missing/builtin names, duplicates, ambiguous names, blocked children and cycles use the same bounded iterative resolution as addresses, in a separate service-custom/service-group namespace. There is no implicit `ALL` or cross-address lookup.

### Explicit decisions, never guessed defaults

`ServiceDecisions(source_sha256, unscoped_binding=None, protocols=(), source_ports=(), disabled_transports=(), zero_ports=())` is a frozen typed assessment input. All decision collections are tuples. The result retains the supplied decisions. Decisions use the logical source item IDs from a first assessment:

- `ProtocolDecision(item_id, 'TCP/UDP/SCTP')`: answers an omitted protocol only.
- `SourcePortDecision(item_id, transport, clause_index, PortRange(first, last))`: answers an omitted source range for exactly one original clause. It does not answer other clauses implicitly.
- `DisabledTransportDecision(item_id, transport)`: explicitly treats an entirely omitted transport field as disabled. No absent TCP/UDP/SCTP field is assumed disabled without this answer.
- `ZeroPortDecision(item_id, transport, clause_index, 'literal'|'disabled')`: resolves zero-only ambiguity. A singleton-zero destination or source raises `unknown_zero_port` without an answer. `literal` preserves literal port zero. `disabled` is accepted only for an entire transport field containing one singleton-zero destination clause with no explicit source. It cannot discard other clauses or override an explicit source. Conflicting disabled-zero and source-port answers reject.

A singleton `0-0` is also zero-only. A genuinely explicit wider range such as `0-65535` is retained as a range, not guessed to be a disabled sentinel. Operator-supplied source ranges containing zero are explicit operator choices, not inferred vendor defaults. No FortiSwitch/FortiSOAR default is treated as FortiGate evidence.

Stale hashes, unknown item IDs, non-custom-service decision targets, duplicate answers, explicit-source overrides, unsupported protocols/transports, invalid clause indices and invalid ranges reject with fixed owned `NormalizationError` codes. Port endpoints and clause indices require exact integers: booleans and floats are rejected. Default-answer fields are bounded; there is no arbitrary user limits API. Answers on inactive source entries still undergo source/shape validation and never activate an excluded feature.

Missing protocol, source range or transport-default evidence produces indexed fixed-code blocking issues and no active resource for that item. Absent protocol/transport accounting uses `node=None`, unknown or operator provenance; answered per-clause source/zero provenance lives on the resulting clause and in retained decisions. An all-disabled/empty service is blocked, never converted to any.

### Accounting, bounds and limitations

Administrative `comment`, `uuid`, `color` fields are explicitly retained metadata. Duplicate fields, unknown explicit fields/protocols, `unset`/`append` and other mutations block selected affected items/scopes. Table and root/wrapper mutation effects are not silently evaluated. Source-bearing fields suppress default repr; issues/errors contain fixed codes and source identities/spans, not names, raw clauses or validator excerpts. Complete original source/AST and sensitive fields remain protected, not redacted or safe to log.

Fixed additional caps: **500,000 selected port clauses**, **500,000 selected symbolic member references**, **100,000 typed decisions** (including a supplied binding). Shared inventory ceilings remain 100,000 edits, 1,000,000 source field-accounting records and 2,000,000 AST visits; missing/default-answer accounting can add at most four virtual fields per custom entry. Parser byte/token/depth caps still apply. Range parsing bounds separator splitting and numeric conversion; it does not materialize ports. No scale/throughput benchmark claim is made.

`assessment_only=True` is constant. Partial source resources may coexist with blockers. `blocked=False` describes the known selected-service blockers only, not category completeness, effective defaults, source equivalence, or readiness of any other feature. The existing `omitted_defaults='unknown'` accounting remains: these decisions resolve only the particular defaults explicitly answered, not every omitted vendor field.

Explicit IP/ICMP/ICMP6 services, protocol-number/type/code semantics and other special service forms remain unsupported/pending. IPv6/FQDN/dynamic/exclusion address forms, schedules, full material-default/version evidence, complete feature categorization and serialized normalized-payload schema/admission remain T05 follow-up. No Cisco HTTP/API body, artifact ID/file, runtime admission, target execution, manager access, deployment or traffic claim is introduced.

### Service verification

New synthetic `test_normalize_services.py` had behavioral RED against the temporary empty assessment stub: **63 failed**, not an import error. Implementation passed **63 tests**; additional decision-conflict, exact-integer-index and per-clause-default tests brought the final dedicated run to **73 passed**.

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_normalize_services.py
73 passed
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration
448 passed
```

All prior tests, including the original 48 address tests and 29+11 parser tests, remained unchanged. No builds, dependency installs, live access, external queries or commits occurred.

## T05.3 explicit IPv6 prefix assessment addendum

### Public API and grammar

`normalize.assess_ipv6_addresses(parsed, *, selected_scope, scope, decisions=None) -> AddressAssessment` is a separate IPv6 entrypoint. It shares the existing address inventory, scoping, field accounting, bounds and iterative graph engine. The existing `assess_addresses` API remains IPv4 with its prior default behavior and accepted default-answer values. No caller silently switches families.

This slice accepts only exact `firewall address6` entries with explicit:

```text
set type ipprefix
set ip6 2001:db8::1234/64
```

The source syntax basis supplied for this slice is the official [FortiGate 7.6.0 CLI reference for config firewall address6](https://docs.fortinet.com/document/fortigate/7.6.0/cli-reference/137851815/config-firewall-address6). It establishes that explicit syntax, not omitted defaults, effective behavior on every release or target support. No additional web/device query was made.

The `ip6` field must contain exactly one IPv6 CIDR value with one slash and an ASCII decimal prefix length 0–128. IPv4 prefixes, absent prefix lengths, scope zones such as `%eth0`, signs/fractions, extra slash/argument forms and invalid IPv6 literals block the entry with `invalid_ipv6_prefix`. An IPv4-mapped IPv6 literal is still IPv6 and remains an IPv6 prefix; it is not reclassified as an IPv4 address object. Explicit host bits are canonically masked while the original token, field node/span and exact source bytes remain intact.

The result uses existing `AddressResource` records with distinct `kind='ipv6_network'` or `kind='ipv6_group'`. Network prefixes are in `network`; no range enumeration, DNS, target body or serialized trusted artifact is produced.

### Defaults, scope and symbolic groups

The same typed `SourceDecisions` can bind previously unscoped source to an explicit VDOM/global context. It can also answer a missing IPv6 type using `TypeDecision(item_id, 'ipprefix')`, bound to the original source SHA-256 and the exact address6 declaration. Stale hashes, unknown/non-address6 IDs, repeated answers, explicit-type overrides and other type answers reject with owned fixed codes. IPv4 assessment still accepts only its original `ipmask`/`iprange` default decisions and rejects `ipprefix` answers.

A missing type raises `unknown_address_type`; a missing `ip6` after the type is established raises `unknown_ipv6_prefix`. A header never supplies either default, and absent prefixes never become `::/0`. No prefix-answer type is implemented: the missing prefix requires source evidence/reimport or a separately reviewed future answer representation. All other omitted material defaults remain unknown, even when this explicit declaration normalizes.

`firewall addrgrp6` retains ordered symbolic exact-case members, including forward/nested references. It resolves only address6/addrgrp6 names in the selected or explicitly bound context. IPv4 names and groups never shadow, satisfy or collide with IPv6 names, even with identical spelling. Other-family IPv4 entries remain pending inventory in this IPv6 API; they are neither normalized nor labeled unsupported by it. The older IPv4 assessor's conservative handling of selected IPv6 entries is unchanged. There is no combined-family category-readiness API in this slice.

Unknown/builtin names such as `all` remain missing-reference blockers unless explicitly declared in the correct namespace. Duplicate names/member fields, ambiguous references, cycles and invalid children block dependent groups; there is no flattening or implicit any. Explicit global, explicit VDOM, unknown scope and source-bound operator binding/provenance follow the existing rules without fallback. Excluded `network_objects` emits no active IPv6 resources; explicit dependency selection is honored and the whole source remains inventoried.

Metadata `comment`, `uuid`, `color` is explicitly retained. Unsupported types (including IPv6 ranges/FQDN), contradictory/repeated fields, extra arity, exclusions, `unset`/`append`, direct table mutations and ambiguous root/wrapper commands remain visible blockers for affected selected entries/scopes. Invalid prefix text is never included in issue/error messages; source-bearing fields still suppress repr.

### Ceilings and verification

No new caller-configurable limits or dependency were introduced. Shared fixed caps remain **100,000 edits**, **1,000,000 source field records**, **500,000 group references**, **2,000,000 AST visits**, plus the existing parser's 256 MiB source and fixed token/statement/nesting limits. Prefix conversion bounds numeric processing before constructing an IPv6 network. Graph processing remains iterative and symbolic; no target-scale performance benchmark is claimed.

New synthetic `test_normalize_ipv6.py` produced behavioral RED against the temporary empty IPv6 assessment stub: **48 failed, 1 passed**. The passing test independently checked unchanged IPv4 decision behavior. After implementation:

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_normalize_ipv6.py
49 passed
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration
497 passed
```

All older tests, including 48 IPv4 address tests, 73 service tests and 29+11 parser tests, were preserved unchanged. Frozen models/parser and service implementation were not edited. Only the new IPv6 tests, shared address engine extension and this IPv6 documentation section changed in T05.3.

This updates the earlier IPv6-pending statement only for explicit literal ipprefix declarations and symbolic addrgrp6 groups. Other IPv6 types, FQDN/dynamic/exclusion forms, IP/ICMP service semantics, schedules, full material-default profiles and serialized normalized-payload schema/admission remain T05 follow-up. `assessment_only=True` and unknown-default provenance remain explicit; partial source assessment is not a whole-category, target, deployment or traffic certificate. No builds, installs, live connections, commits or external research occurred.

## T05.4 IP and ICMP source-selector addendum

### Staged API compatibility

`services.assess_protocol_services(parsed, *, selected_scope, scope, decisions=None) -> ServiceAssessment` assesses transport services **plus** explicit IP/ICMP/ICMP6 selector declarations through the existing shared service engine and symbolic group resolver. The separate entrypoint is a coordinator-approved compatibility choice: older unchanged tests explicitly require IP/ICMP protocols to remain unsupported through the original `assess_services` entrypoint. That original entrypoint remains transport-only. Neither staged helper is complete service coverage or a future combined-admission authority; callers must not treat the old helper as proof that all source services were assessed successfully.

No address code, parser, frozen models, schema, target renderer or serialized-payload admission changed in this slice. Existing `ServiceResource` records gain optional private `ip_protocol` and `icmp` fields; transport/group behavior and existing fields remain intact. These local dataclasses are not a frozen wire format.

### Source evidence and literal bounds

The official [FortiGate 7.4.3 config firewall service custom CLI reference](https://docs.fortinet.com/document/fortigate/7.4.3/cli-reference/198499981/config-firewall-service-custom) documents:

- `protocol`: includes `TCP/UDP/SCTP`, `IP`, `ICMP`, `ICMP6` and other proxy-specific choices; the other choices remain unsupported here.
- `protocol-number`: IP protocol number, range **0–254**, documented default 0.
- `icmptype`: ICMP type, vendor integer range **0–4,294,967,295**, no default shown in the extracted section.
- `icmpcode`: ICMP code, range **0–255**, no default shown in the extracted section.

Research used two generic searches and one official FortiGate page, read in two chunks to get past its navigation. A FortiProxy search hit was not used as FortiGate evidence. No further external lookup was made. The official page does not establish sentinel 0/255 meanings or explicitly establish that the type/code fields apply to ICMP6. A header identifying that release does not supply those facts automatically.

The implemented literal subset is:

```text
set protocol IP
set protocol-number 47

set protocol ICMP
set icmptype 8
set icmpcode 0
```

An explicit IP number **1–254** becomes `kind='ip_protocol'` with a `NumericSelector`. IP number 6 remains an IP-protocol-only declaration, not a TCP destination/source port service; its `transports` is empty. No address-family scope is invented for the general IP protocol declaration.

An explicit IPv4 ICMP type/code in **0–254** becomes `kind='icmp'`, with `IcmpSelector(family=4, type=..., code=...)`. Values must be single ASCII decimal integers; no sign, fraction, range, extra argument or overflow is interpreted. Exact original source fields, ordering and spans remain in accounting. Selector value 255 is not assumed literal or wildcard. ICMP6 selectors have distinct `kind='icmp6'`, `family=6`, and require the additional positive applicability answer described below.

Vendor-valid `icmptype` values **256–4,294,967,295** are explicitly unresolved (`unknown_extended_icmp_type`) unless given a source-bound interpretation. They are not declared invalid merely for exceeding the wire-width subset, truncated to eight bits, or silently made any. Values outside the documented vendor bounds are blocked as invalid selectors.

### Typed source-bound questions and answers

The existing `ServiceDecisions` retains its earlier fields and adds four bounded tuples:

- `network_protocols=(NetworkProtocolDecision(item_id, 'IP'|'ICMP'|'ICMP6'), ...)` answers an **omitted** protocol only. Original `ProtocolDecision` remains restricted to its original transport choice. Contradictory protocol answers or explicit protocol overrides reject.
- `selector_defaults=(SelectorDefaultDecision(item_id, field_name, value), ...)` answers an omitted `protocol-number`, `icmptype` or `icmpcode`, only when applicable to the resolved protocol. Values use the documented bounds above and exact integer types; booleans/floats reject. Explicit fields cannot be overridden. A default answer choosing a sentinel/extended value still requires a separate interpretation.
- `selector_meanings=(SelectorMeaningDecision(item_id, field_name, 'literal'|'any'), ...)` disambiguates source IP number 0 or ICMP type/code 255. It may interpret an extended uint32 ICMP type as `any`, but cannot claim such a value is a literal eight-bit type. A nonsentinel literal such as explicit IP number 47 cannot be changed to any. Unanswered ambiguous values remain blockers. `any` is recorded only as an explicit operator interpretation, never an inferred vendor default or established equivalence.
- `icmp6_fields=(Icmp6FieldsDecision(item_id, 'icmpv6_type_code'|'unknown'|'not_applicable'), ...)` records whether the source's ICMP6 fields have the stated type/code interpretation. Only the positive `icmpv6_type_code` answer permits an otherwise-resolved ICMP6 selector. Unknown/negative answers block without erasing original fields, changing family, or substituting any. Invalid answer values reject.

All answers bind the exact source SHA-256 and logical custom-service item ID. Stale hashes, unknown/group IDs, repeated answers, incompatible selector fields, explicit source overrides and contradictory transport defaults reject with owned safe codes. Transport source/disable/zero decisions cannot be applied to IP/ICMP declarations. The transport-only entrypoint rejects the new answer collections rather than silently ignoring them.

Missing values produce `unknown_protocol`, `unknown_protocol_number`, `unknown_icmp_type`, `unknown_icmp_code` and/or `unknown_icmp6_field_semantics`, never implicit protocol-any or ICMP-any. Selector questions identify the fixed `selector_field` as well as source ID/span. Missing fields retain virtual accounting with unknown/operator provenance. Every numeric `NumericSelector` retains value/any state and explicit/operator provenance, while original source tokens stay unchanged in item accounting. Operator interpretation is an explicit assumption, not independently verified vendor semantics.

### Graphs, accounting and safety

Mixed groups can reference IP protocol declarations, IPv4 ICMP, positively interpreted ICMP6 and transport services, including nested/forward groups. They preserve ordered exact-case symbolic unions; they do not flatten, expand protocols into ports, or fall back to address namespaces or builtin `ALL`. Duplicate/missing/ambiguous members, cycles and blocked children remain blockers. Global/VDOM/unscoped selection and source-bound bindings are unchanged. Excluded `service_objects` emits no active service resource, while the complete source remains inventoried.

Administrative metadata is retained explicitly. Unknown fields, incompatible numeric/port selectors, duplicate material fields, mutations and unsupported source forms block affected items/scopes. Original source values, selectors, hashes and decision fields suppress default repr; errors/issues use fixed codes and identities/spans, not raw source excerpts. Frozen wire models and payload admission remain untouched.

All previous service/inventory/parser caps remain. The **100,000-decision** limit now counts all old and new answer tuples. Numeric parsing checks significant digit length before conversion; each service has at most three source numeric selectors, bounded by the existing **100,000-item** and source-field ceilings. There is no arbitrary caller limit, recursive group traversal, port enumeration or performance benchmark claim.

### Protocol verification and remaining work

The new synthetic `test_normalize_protocols.py` initially produced behavioral RED against the empty new entrypoint: **53 failed**. Coordinator clarification of uint32 ICMP type handling was reflected in this new test file; implemented selector/default tests then passed **56 tests**. Additional incompatible transport-default regressions produced **3 failed, 56 passed** before their fix. Final results:

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_normalize_protocols.py
59 passed
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration
562 passed
```

Every pre-existing test, including the 73 transport-service, 48 IPv4-address, 49 IPv6-address and 6 IPv6-review tests, remained unchanged. No address/parser/frozen-schema/native code was edited. No builds, installs, live connections, DNS queries, commits or subagents occurred.

This advances only the described source-selector slice. Proxy/special service forms, type-specific ICMP behavioral constraints, version-grounded default profiles and interpretations, schedules, remaining address types and serialized normalized-payload admission are still T05 work. `blocked=False` is not source completeness, effective behavior, target acceptance, deployability or a traffic certificate. No Cisco/API body or artifact file/ID is generated.

## T05.5 local-wall-clock schedule source assessment

### API and feature dependencies

`schedules.assess_schedules(parsed, *, selected_scope, scope, decisions=None) -> ScheduleAssessment` is pure in-memory source assessment. It reuses the existing `SourceScope`, frozen feature-selection validation, complete source inventory/identity/accounting, root/wrapper mutation checks and iterative symbolic group resolver without changing those helpers or older APIs.

Schedules are not a ninth feature checkbox. The result's `dependency_features` lists the explicitly selected/approved-dependency `access_policies` and/or `nat` features. If neither is active, no schedule resources are emitted, but every source table/item remains inventoried. Schedule tables keep their exact paths and `feature=None` in the generic inventory rather than pretending to be a new selectable feature or arbitrarily choosing one parent. Both dependency features can be represented simultaneously. This is not dependency-closure analysis or proof every schedule is used by a selected rule.

Recognized source paths are `firewall schedule recurring`, `firewall schedule onetime` and `firewall schedule group`. Other source paths remain inventoried. Explicit global, VDOM and unscoped contexts, source-bound bindings and no-fallback namespace behavior are unchanged. No source ID is an artifact/file descriptor, and no normalized-payload schema or trusted serializer is introduced.

### Evidence-limited literal grammar

Three generic official-document searches were used, with no further external requests. The returned official FortiGate references establish only the following details for this implementation:

- [FortiGate 7.6.6 recurring schedules](https://docs.fortinet.com/document/fortigate/7.6.6/cli-reference/161573977/config-firewall-schedule-recurring): recurring `start` uses `hh:mm`; `day` can list weekdays. The lookup did **not** surface sufficient recurring-end or special-boundary semantics.
- [FortiGate 7.6.6 onetime schedules](https://docs.fortinet.com/document/fortigate/7.6.6/cli-reference/260188243/config-firewall-schedule-onetime): `start` and `end` use **`hh:mm yyyy/mm/dd`**, time first. The reference also has UTC variants, which this slice does not interpret.

Literal weekday tokens are preserved as ordered lowercase weekday names; duplicates, `all`/`always`/`none`, unknown names and alternate spellings are not turned into every day. Literal clocks require two-digit hours/minutes, 00:00–23:59. Dated endpoints require four-digit year and two-digit month/day, with Gregorian validity checked using stdlib `date` (years 1–9999). That calendar bound is an assessment bound, not a statement of each firmware's scheduling capacity/year support.

A recurring explicit `end` is parsed provisionally as local `hh:mm` only with a source-bound `RecurringEndDecision(item_id, 'local_hhmm')` attestation before its declaration can be emitted. This explicitly covers the research gap; it does **not** claim the recurring-end interpretation was verified by the documentation lookup. The raw original field remains explicit source data and its semantic interpretation has operator provenance. Likewise, a group's `set member` tokens are retained symbolically but require `GroupMeaningDecision(item_id, 'symbolic_union')` before an active declaration is emitted; detailed vendor group semantics were not established by these lookups. Unknown/negative interpretations remain blockers.

This narrow slice never shifts a recurring end into tomorrow. Overnight recurring intervals, equal endpoints, end `24:00` and standalone vendor `0` time forms remain explicit questions/blockers. Malformed times/dates and backwards dated intervals block; no swapping, clamping or negative-interval coercion occurs. A dated interval crossing midnight is retained only when both actual dates explicitly establish that order. No calendar horizon, weekday expansion, rolling occurrence list or range flattening is produced.

### Typed answers and provenance

`ScheduleDecisions(source_sha256, unscoped_binding=None, contexts=(), days=(), times=(), recurring_ends=(), group_meanings=(), clock_policies=())` contains bounded immutable tuples:

- `ScheduleContextDecision(item_id, enabled, timezone_name=None)` supplies source-bound activation intent and, for literal schedules, a clock intent. `enabled` is an exact Boolean. Missing status/timezone stays unknown. This is operator context, **not a fabricated FortiOS `set status` or `set timezone` field**. Explicit fields with those names remain unsupported and cannot be overridden by the context answer. Group context must not carry its own timezone.
- `MissingDaysDecision(item_id, ('monday', ...))` supplies an omitted recurring day list only, with 1–7 unique exact weekday tokens.
- `MissingTimeDecision(item_id, 'start'|'end', WallTime(hour, minute))` supplies an omitted recurring endpoint; onetime endpoints require `WallDateTime(year, month, day, hour, minute)`. These are exact integer calendar components, never date offsets; booleans, floats, wrong kinds and invalid dates reject. No explicit field can be overridden.
- `RecurringEndDecision` and `GroupMeaningDecision` retain the source-bound interpretations described above. Group meanings `unknown`/`not_union` block without substituting always or discarding the original membership.
- `ClockPolicyDecision(item_id, verified, fold_policy=None, gap_policy=None)` records an operator-attested named-zone policy. A positive Boolean attestation requires explicit fold choice `first`/`second`/`both`/`reject` and gap choice `skip`/`reject`; it does not apply those choices to timestamps. Unknown/negative policy leaves clock resolution unresolved. Invalid policies, irrelevant group/fixed-clock policy answers and contradictory/duplicate answers reject.

Stale hashes, unknown/non-schedule item IDs, explicit overrides, duplicate answers and wrong decision types fail through safe owned `NormalizationError` codes. Questions retain fixed codes, source IDs/spans and field names; no raw source values are interpolated. Virtual missing/answered fields use `node=None`, unknown/operator provenance. Original fields/spans, complete bytes/hash, all three feature-selection lists and supplied decisions remain retained.

### Clock intent, DST and deliberately unresolved behavior

There is **no** `zoneinfo`, timezone-database read, host-local timezone lookup, epoch conversion or automatic UTC conversion. A syntactically valid named-zone label is preserved as operator intent without certifying that it exists in an installed IANA database; `zone_verified=False` makes that explicit. Numeric FortiOS timezone IDs, including source-global `set timezone 04`, are never mapped to IANA names or inherited into VDOMs automatically. They stay in full source inventory until explicitly bound by the operator.

Only explicit operator bindings `UTC` or `UTC+HH:MM`/`UTC-HH:MM` are treated as fixed-clock intent with no DST (offset syntax bounded to 00:00–23:59). The label/offset is retained; source wall-clock endpoints are not shifted. This is not a claim those labels are accepted by the firewall or target manager.

Named zones without a positive policy retain `local_clock_policy_unverified`, including dates which could be ambiguous/nonexistent. Such a blocker is marked `resolution_only=True`: the valid literal source declaration can remain in `resources` with `dst_semantics='unverified'`, while `blocked=True` and effective/absolute resolution remain false. Thus clock uncertainty does not erase source data or turn it into always, nor does it falsely certify an instant. A positive policy changes only the provenance/state to `operator_attested`; it is not device proof and does not choose/compute an actual fold or gap occurrence.

Every schedule/group resource has **`effective_resolved=False`**, **`absolute_resolved=False`** and **`boundary_semantics='unverified'`** in this slice, even for fixed clocks or operator-attested DST. Endpoint inclusivity, complete source defaults, actual timezone existence, target clock alignment and absolute execution remain later work. `assessment_only=True` is constant. `blocked=False` only means known blockers for this narrow source-declaration assessment have answers; it is not calendar completeness, traffic eligibility, or a whole-category certificate.

### Symbolic groups, safety and ceilings

Groups preserve ordered exact-case membership and forward/nested references within the selected schedule namespace only. Empty/missing/builtin `always` members, duplicates, ambiguous names, cycles and blocked children are issues, never implicit always/any. All traversals are iterative; no group or calendar expansion occurs. Disabled operator-bound declarations retain their endpoints/days and disabled state rather than becoming always. Group resources keep member references, not computed effective calendars.

Administrative `comment`, `uuid`, `color` metadata is explicitly retained. Unsupported schedule types, extra arity, unknown material fields, duplicates and `unset`/`append`/table/root mutations block affected selected resources. No field is silently evaluated as a snapshot update. All original values, names, dates/times, clock labels/offsets and IDs suppress default repr; callers must still protect explicit attribute access and traceback locals.

Fixed extra caps are **100,000 answer records** (including a supplied binding) and **500,000 schedule-member references**. Shared inventory/parser caps still apply: 100,000 edits, 1,000,000 source field records, 2,000,000 AST visits, plus source/token/statement/depth limits. Virtual missing/default context/time fields are additionally bounded by the item/answer caps. Time/date/offset parsing uses fixed-width bounded decimal components, with no caller-supplied limits or truncation. No target-scale memory/throughput benchmark is claimed.

### Schedule verification and remaining work

The new synthetic `test_normalize_schedules.py` produced actual behavioral RED against an empty assessment stub: **58 failed**. Literal/calendar/decision implementation passed **58 tests**; added context-type, disabled-state, unknown-type/group and iterative long-chain tests brought the dedicated file to **67 passed**:

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_normalize_schedules.py
67 passed
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration
629 passed
```

All older tests and APIs remained unchanged. Only new `schedules.py`, new schedule tests and this schedule documentation addendum changed in T05.5. No shared helper, parser, model, native/Rust or service/address implementation was edited. No builds, installs, live connections, DNS queries, LLM integration or commits occurred.

Remaining T05 work includes grounded recurring-end/group/default profiles, special/equal/overnight/24-hour interpretations, effective boundary/calendar/DST resolution, more vendor schedule forms, remaining address/service types and serialized normalized-payload admission. Actual target time-range APIs, capacity, clock alignment, source-to-target comparison and traffic validation remain later stages. There are no artifact IDs/files, serialized trusted payloads, Cisco/API bodies or runtime writes.

## T06.1 source-only networking declaration evidence

`networking.assess_networking(parsed, *, selected_scope: SourceScope, scope: dict, decisions: NetworkDecisions | None = None) -> NetworkAssessment` is a separate, in-memory assessor. It reuses the actual parser AST, `_inputs`, `_inventory`, `_identity`, `_scope_mutations`, inventory/field accounting, issues and symbolic `MemberReference` records. It does not connect to the protected assessment serializer, worker, compiler or any native controller. No shared helper, schema or prior test was edited for this slice. The coordinator-owned `_inputs` context-witness guard is inherited, not independently reimplemented here.

Only direct entries of exact `system interface`, `system zone` and IPv4 `router static` tables can produce source resources. `interfaces_zones` and `static_routes` must be explicitly selected or approved dependencies. An excluded interface category supplies no route dependencies. All source tables/items remain inventoried, including unsupported or unrelated source; unsupported operands are not projected into new resource fields. Exact selected `router static6` tables, including empty ones, are visibly unsupported. Exact `router policy`/`router policy6` tables receive local static-routing blockers without changing their generic inventory classification or interpreting PBR behavior.

The literal subset, supplied by the approved task rather than inferred from a firmware header, is:

- Physical/VLAN interfaces require explicit single `type physical|vlan`, `mode static`, `status up|down`, `vdom <exact-name>` and `ip <IPv4-host> <dotted-netmask>`. IPv4 host addresses are preserved, **not converted into network addresses**; contiguous masks are separately retained with their prefix length. Prefix shorthand, wildcard/noncontiguous masks and extra operands block. A VLAN additionally requires one symbolic `interface` parent and an ASCII decimal `vlanid` from 1 through 4094. Physical declarations with VLAN-only fields block.
- A global wrapper records source location, **not membership in the selected VDOM**. A unique valid explicit interface `set vdom` determines its assignment. Original `source_scope` and table wrapper remain unchanged; item `effective_scope` and resource `assigned_scope` record the assignment. An explicit VDOM wrapper/binding conflicting with its interface assignment blocks. Missing/ambiguous global assignment remains unresolved. Unwrapped exports still need an exact-source-SHA-bound `NetworkDecisions(source_sha256, unscoped_binding=...)`; an explicit `set vdom` alone never authorizes binding an unwrapped export. No other decision/default answers exist. Stale bindings reject with owned errors.
- Zones require explicit nonempty ordered `set interface` members. Members remain symbolic exact-case references, never flattened unions or forwarding proofs. Explicit `intrazone` is unsupported, not interpreted.
- IPv4 static routes require explicit aligned `dst <IPv4-network-address> <dotted-netmask>`, one IPv4 `gateway`, one symbolic `device` and `status enable|disable`. Destination host bits block rather than silently becoming a different route. The canonical aligned prefix, literal gateway and explicit status are source facts only. There is no inferred default route, gateway reachability, recursive route resolution or next-hop behavior.

VLAN parents resolve only to unique compatible physical declarations in the same effective domain. Zone members and route devices resolve only to unique physical/VLAN declarations there. No cross-VDOM/global-name fallback, case folding, builtin `any`, zone-as-device resolution or last-wins collision handling exists. Duplicate interface/zone names share a conservative collision namespace; static route keys have a separate namespace. Invalid interfaces block dependent VLANs, zones and routes through a bounded iterative reverse-edge walk. Unrelated VDOM table mutations do not taint selected declarations; ambiguous selected/global-interface table mutations and root/wrapper mutations remain blockers.

Missing material fields, duplicates, unsupported fields/types and non-`set` mutations block affected declarations. This includes explicit management/secondary/DHCP/aggregate fields and route distance/priority/multipath forms. Every explicit field remains in original accounting; virtual missing required fields retain unknown provenance. There are no metadata exceptions in this minimal networking subset: even an otherwise administrative unsupported explicit field blocks rather than being silently discarded. Omitted vendor defaults remain `omitted_defaults='unknown'`, including omitted intrazone, metrics and management behavior; their absence is not evidence of effective semantics. Down interfaces and disabled routes keep their explicit source state rather than disappearing.

`NetworkAssessment` retains source, selection, decisions, ordered tables/items/resources/issues and blockers. Source-bearing fields suppress repr; original AST/bytes, explicit attributes and traceback locals remain sensitive. Fixed-code issues and spans do not expose raw operand messages. Inventory/parser ceilings are reused; total selected symbolic references are capped at 500,000 during collection. There is no address/member expansion, filesystem/device/network access or caller-configurable limits API.

Every result has `assessment_only=True` and `effective_resolved=False`, including otherwise explicit declarations. Partial resources can coexist with blockers; `blocked=False` certifies neither omitted defaults nor source completeness, management connectivity/safety, effective forwarding, route precedence, target equivalence or readiness. There are no target operations, Cisco bodies, normalized artifact admission or execution authority. These remain later T06 work with independent network/security review.

### Synthetic verification evidence

All runs used the installed interpreter, without builds or installs:

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_normalize_networking.py
```

- Initial behavioral RED against an empty temporary assessment stub: **1 failed**, because the explicit source case incorrectly remained blocked (not a missing-import failure).
- First implementation GREEN: **1 passed**.
- Broader synthetic run: **1 failed, 73 passed**, exposing unrelated-VDOM table-mutation overblocking. The next RED added explicit PBR-accounting expectations: **2 failed, 72 passed**. Correcting local relevance/blocker handling produced **74 passed**.
- Final boundary RED: **1 failed, 83 passed**, exposing acceptance of an empty interface name. Rejection and early reference-budget enforcement produced **84 passed**.

The 84 dedicated cases exercise explicit global assignment and exact-host retention, VLAN/zone/route dependencies, namespace/case isolation, missing/stale/wrong binding, required fields, unsupported semantics/mutations, duplicate declarations/fields, malformed masks/routes/tags, incompatible/missing/cross-domain parents/devices, feature selection, unknown inventory and a reduced reference ceiling. This is synthetic behavioral evidence, not measured statement/branch coverage or live FortiOS validation. The prior feature suite was deliberately **not run as final evidence while shared Python source remained owner-active**; the coordinator must run it after the shared-source freeze. No real source configuration, devices, network calls, builds, installs, commits or pushes were used.

## T06.2 source-only ordered access-policy evidence

`policies.assess_policies(parsed, *, selected_scope: SourceScope, scope: dict, decisions: PolicyDecisions | None = None) -> PolicyAssessment` records in-memory declarations from exact `firewall policy` and `firewall policy6` tables. `PolicyDecisions(source_sha256, unscoped_binding=None)` permits only source-hash-bound unwrapped-scope binding. Shared `_inputs`, `_inventory`, `_identity`, `_scope_mutations`, feature selection, inventory, issues and field accounting are reused unchanged; the selected-context duplicate-witness guard remains the shared owner's responsibility.

`PolicyResource` retains original and effective scope separately, source identity, exact private rule name, table identity, table-local edit order and distinct `ipv4`/`ipv6` family. Explicit action/status (including deny/disabled declarations), ingress/egress, address/service/schedule selectors, logging and each address/service negation survive as source facts. No numeric-key sorting, cross-table merging, family equivalence, implicit accept/enable/ALL/always, default action or FortiOS release behavior is inferred. Required explicit scalar/selector fields plus NAT and inspection-enable intent omissions receive unknown-provenance blocked accounting. All other omitted vendor defaults remain unknown.

`PolicyReference` records role, private exact-case name, candidate namespaces/IDs and `located|missing|ambiguous`, not resolved resources. Address/group namespaces are family-specific; service custom/group and schedule recurring/onetime/group namespaces remain distinct symbolic source candidates. Missing or colliding candidates block; no builtin names or cross-domain/case fallback are assumed. Group inventory can be located without flattening or validating its members: `dependency_semantics_unresolved` remains a blocker. Merely locating source inventory never selects an excluded feature; missing explicit network/service/interface dependency choices block separately. Global-interface wrapper location is not treated as VDOM assignment in this slice, so such interfaces are conservatively unresolved rather than borrowed across domains.

Known identity, NAT and inspection fields retain their private operands in `PolicyIntent`, with fixed category-specific unresolved blockers even when an operand says disable. Nested identity-based-policy declarations receive the identity classification too, while their AST remains private inventory. These are retained predicates/intents, never IP-only replacements or profile-equivalence claims. Unknown fields/operands remain only in blocked source accounting; duplicates, non-set operations, unsupported tables and root/table mutations block. Repeated exact policy tables have uncertain combined precedence and remain separate. Every assessed item/field stays blocked: recorded declarations are deliberately retained in `resources` despite blockers, not admitted as effective policy.

All assessments have `assessment_only=True`, `effective_resolved=False`; selected policy tables additionally receive `effective_policy_semantics_unresolved`, including empty tables. There is no generic packet evaluator, target compiler/API operation, protected serializer/worker integration, approval authority or readiness claim. Inventory/parser ceilings are inherited; the local 500,000 reference budget counts each selector operand and candidate edge **before** candidate-list extension, without group expansion. Source-bearing dataclass fields suppress repr; owned errors contain only fixed codes, not source labels or operands.

### T06.2 synthetic RED/GREEN and freeze evidence

Installed interpreter, dedicated command only:

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_normalize_policies.py
```

- Empty-assessment stub behavioral RED: **1 failed**, because ordered deny/disabled source declarations disappeared (not an import failure); first GREEN: **1 passed**.
- Broader source/accounting/dependency checks: **46 passed**. Added candidate-edge-budget and nested-identity regressions: **2 failed, 46 passed**; fixes: **48 passed**.
- Binding provenance regression: **1 failed, 47 passed**, exposing conflation of original unresolved source scope with operator-bound effective scope. Separate fields and keyword construction fixed it: **48 passed**; final dedicated run **48 passed in 0.17s**.
- Coordinator observed a transient run between the scope-field and constructor edits; it is not presented as independent defect evidence or frozen-state verification. Final production/test freeze was acknowledged after the corrected constructor and GREEN run. Only concrete reviewed fixes may change the frozen source/tests.

The 48 cases cover ordering/disabled rules, explicit omissions/negation/logging/schedules, exact case/domain and IPv4/IPv6 isolation, missing/group/ambiguous references, explicit dependency choices, duplicate/mutation/unknown-field accounting, retained identity/NAT/inspection, bound scope provenance, reduced item/reference ceilings and private repr/errors. These are synthetic source-fact checks, not effective packet/target proof or measured branch coverage. Full aggregate validation is deferred to the coordinator after all shared-source freezes; no full-suite final claim is made here. Only the new policy module/tests and this appended evidence were owned; no shared runtime/schema/core/parser/networking/tests, installs, network/device/real configuration, builds or commits were changed or used.

Coordinator-confirmed network review then identified that non-set material mutations were generically blocked but lacked typed identity/NAT/inspection evidence, and duplicate known fields lost their second typed operand record. The coordinator reopened the freeze only for that correction and authorized a new `test_policy_intent_regression.py`, leaving existing tests untouched. Its behavioral RED was **12 failed**: nine append/unset/unselect intent cases and three duplicate-field cases. Moving material classification ahead of validity/duplicate handling preserves each known field's private typed evidence without assigning mutation results to effective scalars. AST/accounting still retains the original operation and all fields remain blocked. Combined verification:

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_policy_intent_regression.py sidecar/tests/firewall_migration/test_normalize_policies.py
60 passed in 0.18s
```

Production/tests were explicitly re-frozen after that GREEN run, pending coordinator review. No aggregate/full-suite final claim is added by this correction.

A subsequent coordinator-confirmed Python review authorized three narrowly scoped corrections and a new `test_policy_review_regression.py` (existing tests remain untouched):

- Generated output has separate hard ceilings: `policies.MAX_GENERATED_FIELDS = 100_000` virtual missing-field accounting records and `policies.MAX_ISSUES = 100_000` issues per assessment. The checks run **before** construction/appending of the next record; overflow raises fixed `NormalizationError('assessment_limit')`, without truncation or partial result. Root/scope-mutation issues use the same issue guard. These ceilings supplement, rather than replace, the inherited explicit inventory limits and the local reference/candidate-edge budget. Small monkeypatched boundary cases cover 14/15 generated records, 16/17 issues and zero-budget root issues; no large source/allocation is needed.
- The coordinator explicitly extended ownership to one shared `_inputs` validation line: `SourceDecisions.source_sha256` must have exact type `str` before source-hash comparison. This is the sole exception to the original unchanged-shared-helper scope described above. Spoofed equality objects, string subclasses, `None` and integers now reject as `invalid_decision` in direct shared, policy and networking entrypoint regressions. Correct strings retain existing stale-hash behavior. No schema, worker or networking implementation was changed.
- Selected-domain and unresolved-scope access table fields now return blocked accounting, matching their table-level blockers; unselected and other-domain table accounting is preserved. This includes table-root `purge`, which previously remained pending despite blocking diagnostics.

The new review-regression behavioral RED was **16 failed, 2 passed**; combined GREEN was **78 passed in 0.18s** using:

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_policy_review_regression.py sidecar/tests/firewall_migration/test_policy_intent_regression.py sidecar/tests/firewall_migration/test_normalize_policies.py
```

Production/tests were again explicitly re-frozen after GREEN. Aggregate validation remains coordinator-owned after all shared-source freezes; no full-suite final claim is made by this evidence.
