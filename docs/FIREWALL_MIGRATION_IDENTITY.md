# Offline source identity assessment

## Boundary

T08 bounded **source declaration assessment only**, not effective identity, a compiler, an AD query, target selection, deployment, approval, or traffic-equivalence authority.

```python
assess_identity(parsed, *, selected_scope: SourceScope, scope: dict,
                decisions: IdentityDecisions | None = None) -> IdentityAssessment
```

`assessment_only=True`, `effective_resolved=False`, and `target_binding_resolved=False` are immutable non-init fields. `declaration_complete` describes this bounded literal declaration subset. `source_mapping_blocked` reports unresolved/unsupported source declarations; **False does not establish AD, category readiness, migration support, effective policy, target compatibility, or enforcement**. Explicit complete declarations remain useful even though mandatory target requirements and live behavior remain unresolved. LDAP product defaults to unknown. An operator attestation never verifies it.

All selected-VDOM identity declarations and policy identity selectors are inspected, including unsupported declarations, independently of feature checkbox readiness. There is no category readiness/admission API here. Unknown non-identity policy details also remain conservatively unresolved rather than being interpreted by this slice. No UI, IPC, native, parser, existing normalizer/assessor, worker, schema, persistence, or existing test is changed. The protected UI IPC probe is not retried or bypassed. Existing v1/v2 bodies are unchanged. A later jointly reviewed body version must integrate NAT, identity, and inspection once; full inspection profiles are a separate slice.

## Trusted computing base and owned graph

The TCB is the existing FortiOS parser (including spans, scopes, source hash and resource caps), `normalize._inputs`/scope validator, `_inventory`, `_identity`, `_scope_mutations`, this allowlist/decision validator, and the caller that protects source-derived data. Inputs must come from the parser; arbitrary forged in-process ASTs are not a supported untrusted input interface. Inventory and AST are used **transiently**. Other assessors' private AST-retention pattern is deliberately not reused.

The returned graph consists of frozen slotted owned tables, resources, fields, enum facts, references, questions, requirements, issues, scopes, and spans. It retains no `ParsedConfig`, `Node`, `TableInventory`, `InventoryItem`, `FieldAccounting`, raw source bytes, or original decisions object. Names of objects are not copied into resource records. Original/effective scope, scope provenance and table-local edit order are preserved; order is not certified effective precedence. Nested match structures are linked through opaque IDs, not flattened.

Only allowlisted enum operands and needed reference labels/opaque remote group names can be copied. Unknown field names become `None`; **all unknown operands are omitted**, including invalid enum values. Known endpoints, LDAP base/search strings, bind username, password/ENC material, private-key values, collector secrets, connector-source values and read-only IDs are not copied. Known credential fields receive omitted-sensitive presence accounting. This is an operand allowlist, not a blacklist-only sanitizer. Unknown fields/commands and mutations remain visible by fixed codes, opaque IDs and spans. DNs are opaque labels: no DN-to-AD-DNS parser, LDAP query or recursive directory/group walk exists.

Reference labels, remote group labels and scopes are protected data with `repr=False`; **they are not universally secret-free**. A source author can put sensitive text in a known label. Do not use a generic dataclass/asdict serializer, generic log/traceback-local capture, or automatically publish this graph. Errors expose fixed owned codes only and do not chain caught validator errors. Caller traceback handling must not capture locals or the original parsed input. The tests inspect the entire reachable returned graph and error text, not merely a sanitized serialized view.

## Source grammar evidence and limits of inference

The official pages below were read as public generic documentation, including their command details after navigation text. They are **reference grammar**, not exact-build/default or live-behavior certification. FortiOS 7.4/7.6 are source-family candidates, not certified releases. Omitted defaults are not guessed.

| Evidence | Literal treatment and explicit non-inference |
|---|---|
| [FortiOS 7.4.3 user group](https://docs.fortinet.com/document/fortigate/7.4.3/cli-reference/328136827/config-user-group) | `group-type firewall|fsso-service|rsso|guest`. `member` is heterogeneous user/peer/LDAP/RADIUS/external identity-provider names, **not recursive user-group union**. Nested `config match` has remote authentication `server-name` and remote user/group `group-name`. Only the bounded firewall-group/LDAP path is a candidate; other modes remain visibly unsupported. |
| [FortiOS 7.6.0 user ldap](https://docs.fortinet.com/document/fortigate/7.6.0/cli-reference/590785459/config-user-ldap) | `type simple|anonymous|regular` is search authentication, **not directory product**. `group-member-check user-attr|group-object|posix-group-object`; membership fields include `member-attr`, `group-filter`, `group-object-filter`, `group-search-base`. This reference lists `search-type recursive` only, not an invented `nested` enum. `secure disable|starttls|ldaps` and endpoint/port presence are declarations only. |
| [FortiOS 7.6.6 user fsso](https://docs.fortinet.com/document/fortigate/7.6.6/cli-reference/614401817/config-user-fsso) | Numbered collector `server[2..5]`, port and password fields. `ldap-server` is group-information lookup; `user-info-server` is user-information lookup: distinct relationships, not the collector endpoint itself. Polling is `ldap-poll` plus documented filter/interval fields. Transport-related declarations include `ssl`, host/IP verification, trust certificate, SNI, source addresses/interface/VRF. **No generic `poll` or `transport` field is inferred.** FSSO configuration is not evidence of fresh/live user-IP maps. |
| [FortiOS 7.6.6 user adgrp](https://docs.fortinet.com/document/fortigate/7.6.6/cli-reference/345929480/config-user-adgrp) | `connector-source` is a string. Read-only integer `id` is not established as an AD GUID, SID or Cisco identifier. `server-name` names the FSSO agent. Values of connector-source/id are not copied or used as a domain identity. |
| [FortiOS 7.6.0 IPv4 firewall policy](https://docs.fortinet.com/document/fortigate/7.6.0/cli-reference/333889629/config-firewall-policy) | `groups`, `users`, `fsso-groups`, `fsso-agent-for-ntlm` are distinct. No standalone `fsso`/`rsso` field support or policy6 applicability is inferred. Unsupported selectors and policy6 use stay visible and blocked. |
| [Cisco FMC 7.6 ISE/ISE-PIC guide](https://www.cisco.com/c/en/us/td/docs/security/secure-firewall/management-center/device-config/760/management-center-device-config-76/identity-ise.html) | Integration has realm/identity-policy, pxGrid approval/trust/certificate, release and deployment prerequisites. Session mappings and SGT/IP feeds are distinct; ISE-PIC is not interchangeable with all ISE capabilities. Configuration does not establish enforcement. Historical entitlement wording in a guide is not a current license recommendation or target support matrix. |

`policies.py` currently omits `fsso-groups` from `_INTENT['identity']`. This module independently reads the **original AST**, locating that field without depending on the lossy intent projection. No shared policy code is fixed here. A future shared immutable, allowlisted source-selector seam should be reviewed jointly before integrating the next body version.

## Relationships and dimensions

Exact case and exact effective source scope only. No root/global fallback, cross-VDOM matching, guessed VDOM, name normalization, last-wins resolution, recursive union, group expansion, or rewritten effective facts.

- IPv4 policy `groups` → `user group`.
- IPv4 `fsso-groups` → `user adgrp`; adgrp `server-name` → `user fsso`.
- IPv4 `users` → individual users, explicitly unsupported as an AD-group migration path.
- NTLM-agent selectors remain a distinct unsupported authentication path, not a group.
- Firewall-group members and match-server references search their applicable heterogeneous namespaces. Local/peer/RADIUS/external-auth paths are unsupported. Same-name heterogeneous collisions and duplicate declarations remain ambiguous, never silently selected.
- Collector LDAP-group lookup and user-info lookup → `user ldap`, independently.
- Existing nested match structures link their parent group and opaque remote directory label. Repeated match edit IDs in different groups do not collide. Incomplete/ambiguous match structures require reimport, not arbitrary relationship replacement.

Each resource separates **directory membership**, **search authentication**, **user-IP acquisition**, and **enforcement**. Configured membership/search or recursive options do not establish nested group results; LDAP does not imply AD; a collector does not establish fresh user-IP mappings; none establishes enforcement. Local, RSSO, guest, other SSO, captive, VPN/other unsupported constructs remain visible. No IP-only fallback is produced.

## Source-bound operator answers

`IdentityDecisions`, `MissingValueDecision`, `RelationshipDecision`, and `DirectoryAttestation` are frozen slotted exact types. Tuple containers, exact string/enum types, the exact source SHA-256, an explicit unscoped binding, bounded counts, known IDs, scope, duplicates and eligible fields are checked. Nothing grants approval authority.

- Missing `group-type` or LDAP `type`/`group-member-check` can receive only a bounded enum answer and only when wholly absent on an otherwise unambiguous supported declaration. Explicit, unset/append/mutated, duplicate and unsupported facts cannot be repaired by an answer. Operator values receive virtual field accounting and OPERATOR provenance.
- The currently answerable relationship is a **wholly absent adgrp `server-name`** on an existing unambiguous adgrp declaration. Its emitted question lists only existing, same-scope, declaration-complete FSSO candidates. An answer selects one candidate ID, adds an OPERATOR reference/virtual field, and preserves the answered question. It does not establish live identity. Multiple eligible candidates are not auto-selected.
- Explicit missing/ambiguous references, heterogeneous semantic uncertainty, duplicate source facts, absent policy selectors, and absent/incomplete match structures are not freeform replacement opportunities. Reimport is required; an answer cannot retarget an explicit name, invent a group/server, override a duplicate, choose a wrong kind/scope, or answer a nonexistent question.
- Directory attestations target an exact same-scope LDAP item and contain only `active_directory|other|unknown`, tagged **OPERATOR**, never verified. They do not change source facts or establish target correspondence/enforcement.

## Mandatory later requirements

Each identity-dependent policy gets unresolved requirements for:

1. Exact manager/domain/device and supported release.
2. AD realm, exact directory identity, and target group/user IDs, not display names.
3. Verified source-to-target directory correspondence.
4. Supported user-IP architecture, trust, reachability, certificate, version and license evidence.
5. Unknown/stale/logout/reused-IP/outage behavior.
6. NAT stage, shared-IP and multiuser behavior.
7. IPv6 identity coverage.
8. Nested directory membership evidence.
9. Correct/wrong/unknown/stale identity enforcement evidence.

No ISE/PIC/TS Agent is selected by product label or obsolete entitlement text. No source configuration or operator statement certifies a live target. Target discovery, exact release/capabilities, body integration, target binding and live AD-backed enforcement remain later gates.

## Bounds and verification

Existing parser caps: 256 MiB source, depth 128, 2,000,000 nodes, 1 MiB token, 4 MiB statement and 65,536 tokens per statement. Existing inventory caps: 100,000 items, 1,000,000 fields and 2,000,000 visited nodes. This module additionally enforces:

- **500,000 combined reference operands and candidate edges**, charged before allocating per-reference candidate tuples or answer candidate outputs.
- **100,000 decisions including an unscoped binding**.
- **100,000 combined issues and questions**.
- **100,000 virtual fields**, within **1,000,000 combined original inventory fields (including unrelated slices) plus virtual fields**.
- At most 1,000,000 destination requirement records; no truncation on any cap.

Processing is iterative and namespace-indexed; it never traverses directory membership or recursively expands a large group. A synthetic 1,500-group chain verifies that group names are not treated as recursive unions. Small monkeypatched caps test budgets without huge inputs. These are algorithmic guards, not measured worst-case memory/CPU certification; transient inventory construction remains part of the existing TCB.

TDD began with an actual callable stub and a source-behavior assertion: **1 failed**, not a missing-module import. Subsequent behavioral RED runs exposed credential-presence handling, empty LDAP declarations, owned table accounting, nested-match scope, unsupported enum overrides, missing relationships, combined accounting and vendor-grammar mistakes before their GREEN fixes. The handwritten tests cover policy/group/LDAP and policy/adgrp/FSSO/LDAP chains; heterogeneous/case/scope collisions; unknown AD and operator-not-verification; missing/stale/override/duplicate/mutation answers; nested matches; the original-AST `fsso-groups` gap; whole-graph secret/unknown canaries; caps; and useful literal completeness with unresolved target requirements.

Final verification is performed on a frozen implementation/test snapshot: dedicated identity tests, then the complete Python firewall-migration suite plus existing mocked FMC tests. These checks do not build the app or contact a manager/directory/device. No native/platform/build or live-enforcement certification is implied. Exact final commands/counts and freeze hashes are reported in the session result.
