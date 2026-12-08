# Policy VIP source references

## Bounded correction

IPv4 `firewall policy` `dstaddr` now locates exact-case source names in the established effective scope across `firewall address`, `firewall addrgrp`, then `firewall vip`. Candidate IDs retain namespace order and source occurrence order within each namespace. Multiple matches remain ambiguous; neither an address nor a VIP wins. Other roles, IPv6 policies, other VDOMs and global-wrapper fallback are unchanged. VIP groups remain outside this bounded lookup; they are not flattened or admitted.

The coordinator supplied the confirmed source evidence: [FortiGate 7.4.3 static virtual IPs](https://docs.fortinet.com/document/fortigate/7.4.3/administration-guide/510402/static-virtual-ips) documents VIPs as IPv4 policy destination references. This is release-specific source evidence, not target certification. No public HTTP or device query was made here.

This supersedes only the policy-to-VIP lookup limitation recorded in `FIREWALL_MIGRATION_NAT.md`. Standalone NAT literal assessment and all its other limitations remain unchanged.

## APIs and dependencies

No public signature, component, body field, schema enum or version changed. `assess_policies` retains its existing `PolicyReference` representation; v2 retains role/state/candidate IDs without raw reference names or operands. There is no synthetic `PolicyIntent` label for destination NAT.

Any matching VIP candidate, including one in an ambiguous collision, adds the existing `nat_semantics_unresolved` issue on the policy source item. Excluded NAT additionally adds `unselected_feature_dependency`. Feature scope is never silently expanded. Reporting-only blocked features remain a subset of selected/approved features; excluded NAT is not added to that summary. Located does not mean resolved, valid NAT content, target existence or permit/DNAT behavior.

V2 relationship checks admit VIP IDs only for IPv4 destination address references from actual same-scope inventory. Existing candidate-state, complete namespace evidence and candidate-order checks apply. VIP candidate edges additionally require the NAT blocker and, when NAT is excluded, the unselected-dependency blocker. Other-role/family/namespace/scope forgeries reject. Withheld selector names cannot be authenticated from a no-original draft; exact original-source reprojection covers name/case and the entire updated projection.

## Preserved trust boundary

All selected policy tables/items remain blocked with effective resolution false. Source identity, table-local order, repeated references, disabled status, action, schedule, identity intent, logging and negation are preserved. Unknown VIP contents are not validated by location and produce no NAT resource in v2. The six-component closed shape, native root bindings and original-source exact comparison remain unchanged. The default four-component v1 3,105-byte golden remains unchanged.

There is no NAT compiler, automatic flattening, effective NAT/policy evaluation, target body or target rule. Global interface assignment remains a separate unresolved integration limitation. Source UI/protected IPC verification remains blocked by the unrelated API probe; it was not retried, worked around or treated as verified. No Root UI/MCP/app-data access occurred.

## Verification and freeze

New tests use only synthetic source through the direct assessor and v2 build/load/reprojection boundaries.

- Initial run: 3 failed, 8 passed; one failure was a duplicate schedule in the synthetic fixture and was corrected before production changes.
- Confirmed behavioral RED: 2 failed, 9 passed. An existing VIP was incorrectly missing, and address/group/VIP collision evidence omitted the VIP.
- GREEN after bounded production correction: 11 passed; expanded dependency-tampering and repeated-reference checks: **14 passed in 0.85s**.
- Python source and tests explicitly frozen before aggregate validation and main Python/network review handoff.
- Frozen full feature plus mocked FMC suite: **1,146 passed in 12.17s** (the unchanged 1,132 baseline plus 14 new tests), including old v1/golden and NAT checks.

Commands used the already-installed interpreter:

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_policy_vip_reference_regression.py
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration sidecar/src/ccie_sidecar/test_fmc.py
```

Only `policies.py`, `assessment_v2.py`, the new regression test and this document are owned. No existing tests, v1/schema, worker, native, NAT, parser or normalization code changed. No subdelegation, installation, external network/device/real configuration, build or commit occurred. Passing synthetic/mocked checks is not live validation, IPC verification, measured branch coverage, independent review or a traffic certificate. Main Python/network reviews remain pending; freeze is a handoff, not their completion.
