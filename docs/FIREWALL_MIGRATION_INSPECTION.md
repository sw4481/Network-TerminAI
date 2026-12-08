# Firewall Migration — Offline Inspection Source Facts

## Scope and API

T08 is an **offline, private, assessment-only** source-fact slice. It neither converts protection policies nor connects to FortiGate, a device, FMC, cdFMC or a licensing service.

```python
assess_inspection(
    parsed: ParsedConfig, *, selected_scope: SourceScope, scope: dict,
    decisions: InspectionDecisions | None = None,
) -> InspectionAssessment
```

Only the new `sidecar/src/ccie_sidecar/firewall_migration/inspection.py`, its new dedicated test file and this document belong to this slice. The identity implementation has a separate owner. Existing policy/normalization/schema/worker/native/UI code and existing tests are unchanged. There is no IPC registration, worker dispatch, serializer or LLM forwarding. A later **joint NAT/identity/inspection body-version review** is required; v1/v2 are unchanged now. Protected UI/API probes are not an alternative integration route and were not attempted.

The public API reuses `_inputs`, `_inventory`, `_identity` and `_scope_mutations` transiently. It owns frozen, slotted result records containing only source SHA, source/effective contexts and scope provenance; opaque table/item/field/reference IDs; spans and per-table declaration order; fixed field/role/namespace codes; allowlisted typed enum strings/provenance; candidate IDs/location states; accounting, questions, issues and requirements. Order is **not** effective access/decryption precedence.

## Explicit facts, not effective protection

Modeled policy roots are exactly `config firewall policy` and `config firewall policy6`. The explicit scalar allowlist is:

- `utm-status`: `enable | disable`;
- `inspection-mode`: `flow | proxy`;
- `profile-type`: `single | group`;
- `status`: `enable | disable`, observed only, with no omitted default.

With inspection selected, policy control omissions produce source questions, even on a policy with no explicit inspection intent: absence does not establish UTM-disabled behavior. With inspection unselected, only retained access policies with observed inspection intent require inspection dependency approval. Profiles/dependencies observed in this case are labeled `dependency_observation_only`, not automatically selected. Unrelated feature selections produce no inspection blockers.

There are seven finite reference roles and exact namespaces:

| Role | Source namespace |
|---|---|
| `profile-group` | `firewall profile-group` |
| `av-profile` | `antivirus profile` |
| `ips-sensor` | `ips sensor` |
| `webfilter-profile` | `webfilter profile` |
| `dnsfilter-profile` | `dnsfilter profile` |
| `application-list` | `application list` |
| `ssl-ssh-profile` | `firewall ssl-ssh-profile` |

References locate declarations by **exact case, exact namespace and same effective source context only**. There is no global fallback, built-in profile catalog, similarity, display-name mapping, namespace preference or last-wins rule. Duplicate declarations are ambiguous. Table/wrapper mutations, repeated table contexts and unresolved contexts cannot establish an unambiguous location. A reference can be `located`, `missing`, `ambiguous` or `unresolved`; every present modeled reference which cannot be located receives a question. A located declaration with unsupported contents is still only a location fact, not proof of effective contents.

Disabled policies and explicit UTM-disabled declarations retain all observed references. Missing optional protection roles have **no observed reference**, not an invented missing-required-profile issue or an inferred default. An IPS-only policy does not require six additional profiles. Group members are independent protection-role edges, never a recursive union or strongest-wins evaluation. Group-to-group dependencies are explicitly unsupported. Mixed policy group/single references or contradictory explicit `profile-type` declarations block complete declaration facts.

One profile leaf is allowed: **exact `antivirus profile`, source header release `7.6.4`, single-operand `set feature-set flow|proxy`**. Its fact provenance is `EXPLICIT_FORTIOS_7_6_4_CLI`. Other releases, unknown/conflicting header releases, other namespaces, malformed arity and invalid literals do not enter this allowlist. This is an explicit lexical source fact supported by that release's CLI reference, not a generic default or certification of an exact build. No missing profile leaf is defaulted or answered by an operator decision.

All other material profile leaves are unsupported with presence/span accounting and no operands. Nested properties are represented by an `unsupported_subtree` accounting record whose byte span covers the **entire opaque subtree**, including every descendant; descendants are not semantically walked/converted or expanded into signature/category/action records. Certificate tables are never selected or interpreted. Extra group/policy roles, including documented `profile-protocol-options`, `videofilter-profile`, `cifs-profile`, `ips-voip-filter`, email/DLP/file/ICAP/VoIP/WAF/SSH/SCTP roles, get explicit unsupported-material codes and accounting rather than disappearing. Unknown spellings get a `None` field code, not a copied unknown name. This bounded root/leaf allowlist is not complete inspection-category inventory coverage.

`declaration_complete` and `explicit_facts_complete` describe only this slice's explicit controls and declaration/reference-location/accounting facts. They are **not** category coverage, effective policy, dependency-execution closure, G2/G4 readiness or target support. Useful complete facts may coexist with unresolved requirements. These result flags are invariant:

```text
assessment_only = true
 effective_protection_resolved = false
 target_equivalence_resolved = false
```

A flow/proxy label or matching source labels never resolve effective engine architecture. Even empty declared profiles do not prove defaults, signatures, inspection, actions or enforcement.

## Private result graph and decisions

No result record retains `ParsedConfig`, AST nodes, source bytes, `TableInventory`, `InventoryItem` or `FieldAccounting.node`. Reference labels are used transiently for exact matching and are not retained, even privately. Unknown field names/operands, arbitrary names bags, secret/password/key/certificate bodies and endpoints are absent from the **entire** returned object graph, not merely hidden by a serializer. Only fixed enums are copied as literal values. IDs are source-hash/span/path-bound opaque hashes; spans do not contain source text. Source/effective context identifiers are intentionally retained privately. Private IDs, context objects, facts, collections and the source SHA are omitted from normal repr. No logging is implemented. Fixed error messages carry owned codes only; callers must not capture traceback locals or forward private results to logs/LLMs.

`InspectionDecisions(source_sha256, unscoped_binding=None, missing_values=...)` accepts a bounded tuple of `MissingInspectionValue(item_id, field_code, value)` for genuinely absent policy `utm-status`, `inspection-mode` and `profile-type` only. Answers are bound to the exact source SHA, owner ID and field. They receive `OPERATOR` provenance and an answered source question, never release-default/target-verification provenance. Explicit values, unset/append/malformed/duplicate occurrences and unstable declaration contexts cannot be overridden. Duplicate, invalid, stale and unused answers fail closed. There are no reference-creation, duplicate-selection, profile-invention, target-equivalence, licensing or mapping-approval answers.

## Unresolved destination requirements are blockers

Requirements remain unresolved for every observed family (group, intrusion, file/malware, application, URL/DNS, TLS and policy inspection):

- Exact target release/build, device, API support/capabilities and licenses, without entitlement guesses.
- Release-grounded source defaults and effective architecture; correct target policy/signature/category/application identities, not a display-name/signature-number/category-ID certificate of equivalence.
- Correct family-specific actions, rule/action ordering and failure behavior; file control versus malware inspection and application versus URL/DNS protection remain distinct.
- **TLS architecture, direction, privacy, certificates, client/server trust, exclusions and undecryptable/error behavior** whenever a TLS role is observed. An `ssl-ssh-profile` label is not a CA, key, trust, decryption or coverage proof. This is not a harmless unassigned preparation stage; forced bypass, removal and automatic replacement are not supported.
- Separate human approval of any different-vendor replacement mapping, with residual **vendor non-equivalence retained**.
- G4 positive, negative, encrypted, bypass and failure **live evidence**. None is available from this offline implementation or synthetic tests.

No same-name mapping, silent bypass, generic full IPS-signature/web-category/DNS-action converter or certificate traversal is provided. Unresolved requirements cannot be satisfied by the missing-control decision API.

## Bounds and verification

Parser ceilings are reused: 256 MiB source, depth 128, 2,000,000 nodes, 1 MiB token, 4 MiB statement and 65,536 tokens per statement. Shared inventory ceilings remain 100,000 items, 1,000,000 fields and 2,000,000 visited nodes. Additional module ceilings are checked before allocation/append:

- **500,000 combined reference operands and candidate edges**, including malformed reference operands. Candidate ID tuples are shared with questions, not independently expanded.
- **100,000 decisions**; **100,000 combined generated questions, issues, requirements and virtual accounting fields**.
- **100,000 output literal facts**, **1,000,000 output accounting fields**, **2,000,000 output records**.

Overflow raises fixed `assessment_limit`; it never truncates, returns a partial assessment or expands dependency graphs. Fixed known-role traversal and opaque unsupported subtrees avoid recursive profile/cycle evaluation. These ceilings are conservative assessment limits, not performance/capacity certification.

The NEW `sidecar/tests/firewall_migration/test_inspection.py` uses independently handwritten synthetic configs and expected facts. Initial behavioral RED reached the implementation stub (not a missing-module/import failure). Additional REDs demonstrated missing AV release provenance/leaf extraction and omitted-policy-control handling before their corrections. Dedicated coverage includes all observed single roles, distinct group edges, IPS-only absence, scope/case/namespace/duplicates, omitted/unset/conflicting controls, disabled references, unsupported extra roles/subtrees, whole-result canary privacy, TLS non-proof, stale/override answers, exclusions/dependency approval, IPv6 and small patched budgets/shared inventory ceilings. Existing tests are untouched. Final verification on a frozen source/test/doc snapshot is the dedicated suite followed by the full stable feature suite plus existing mocked FMC tests; exact results/hashes are reported separately. No installs, builds, real configurations or manager/device calls are part of this verification.

## Public evidence and assumptions

Read-only generic official documentation was retrieved during this slice; no user/customer data was sent. These references establish **candidate CLI shapes and target design dependencies**, not exact-build support or cross-vendor equivalence:

1. [FortiOS 7.6.0 firewall policy CLI](https://docs.fortinet.com/document/fortigate/7.6.0/cli-reference/333889629/config-firewall-policy): explicit control enum choices and the seven named reference fields. Omitted defaults are deliberately not imported.
2. [FortiOS 7.4.0 profile-group CLI](https://docs.fortinet.com/document/fortigate/7.4.0/cli-reference/287620/config-firewall-profile-group): additional roles, including `cifs-profile`, `ips-voip-filter`, `profile-protocol-options` and `videofilter-profile`. These are material, not permission to discard unsupported roles.
3. [FortiOS 7.6.4 antivirus profile CLI](https://docs.fortinet.com/document/fortigate/7.6.4/cli-reference/110338989/config-antivirus-profile): top-level `feature-set flow|proxy` and nested protocol/content-disarm controls. Only the exact release/path explicit leaf above is modeled; nested controls are opaque unsupported material.
4. [FMC 7.6 encrypted traffic overview](https://www.cisco.com/c/en/us/td/docs/security/secure-firewall/management-center/device-config/760/management-center-device-config-76/m_encrypted-traffic-overview.html) and [encrypted traffic policies](https://www.cisco.com/c/en/us/td/docs/security/secure-firewall/management-center/device-config/760/management-center-device-config-76/encrypted-traffic-policies.html): inbound/outbound architecture, certificates/trust, privacy/exclusions, action ordering and undecryptable/error decisions.
5. [FMC 7.6 file policies](https://www.cisco.com/c/en/us/td/docs/security/secure-firewall/management-center/device-config/760/management-center-device-config-76/advanced-access-file.html): file/malware actions differ, depend on access-policy attachment/licenses/deployment mode/protocol scope, and have operational/failure constraints. No exact target capability or entitlement was queried.

FortiOS 7.4/7.6 families remain **candidates**, not exact-build certified support. The local SUPPORT/T08 plan supplies the offline boundary and later human/live gates. Source header metadata and operator answers are evidence of their own provenance only, not independent verification of source behavior, target licensing or enforcement.
