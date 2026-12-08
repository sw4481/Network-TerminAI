# Address metadata validation boundary

## Scope and evidence

This is bounded offline source validation, not FortiGate appliance admission validation, a release compatibility matrix, target readiness, or migration/equivalence certification. No network, live configuration, device, manager, app build, settings, or protected IPC probe was used in this slice.

Prior read-only research supplied by the coordinator inspected these official FortiOS **7.4.9 and 7.6.0** CLI reference tables only:

- `config firewall address`: <https://docs.fortinet.com/document/fortigate/7.4.9/cli-reference/306021697/config-firewall-address> and <https://docs.fortinet.com/document/fortigate/7.6.0/cli-reference/306021697/config-firewall-address>.
- `config firewall addrgrp`: <https://docs.fortinet.com/document/fortigate/7.4.9/cli-reference/301511994/config-firewall-addrgrp> and <https://docs.fortinet.com/document/fortigate/7.6.0/cli-reference/301511994/config-firewall-addrgrp>.

Those tables describe GUI icon `color` as integer 0..32 and `comment` as var-string, maximum 255 characters. A quoted empty string is an operand; an absent operand is not. This implementation caps decoded Python string length, not UTF-8 byte length. Unicode byte-versus-character accounting was not independently established; no speculative ASCII-only comment constraint is introduced.

UUID logging evidence from the same predecessor research: <https://docs.fortinet.com/document/fortigate/7.4.9/administration-guide/313871/source-and-destination-uuid-logging> and the corresponding <https://docs.fortinet.com/document/fortigate/7.6.0/administration-guide/313871/source-and-destination-uuid-logging>. UUID is autoassigned/resettable source identity and log-correlation metadata, **not cosmetic-only information, Cisco target identity, or equivalence proof**. Existing synthetic fixtures use arbitrary labels (`00000000`, `synthetic`); no UUID-format validation is appropriate here.

## Admission and compatibility limits

The shared `_assess_addresses` serves IPv4 `assess_addresses` and IPv6 `assess_ipv6_addresses`. Inspected documentation did not establish `address6`/`addrgrp6` limits. Therefore new bounds apply only to IPv4 address/addrgrp, and IPv6 metadata behavior remains unchanged; that is a documented gap, not validation of malformed IPv6 metadata.

IPv4 comment/color require one decoded operand. Comment accepts empty, Unicode, and decoded escaped text up to 255 characters. Color requires nonempty ASCII decimal digits and numeric value 0..32. Leading zeroes remain allowed; removing them before the bounded integer conversion avoids Python's large-integer conversion limit without widening the numeric range. No missing-field defaults are inferred.

UUID operand arity and format remain unchanged, including legacy arbitrary/multiple labels; this is compatibility preservation, not a claim that FortiOS admits those values. Missing operands still encounter the existing statement-shape blocker. Valid metadata keeps `retained_metadata` disposition in the private source assessment. Unknown/material fields remain blockers: associated-interface, allow-routing, fabric-object, tagging/category/tags, exclusions, group type/folder semantics, and ZTNA category are not silently accepted. Visibility/status semantics were not established by the inspected tables. Existing duplicate-field/name, mutations, nested-configuration and dependent-group blocking are not bypassed.

## Traced consumers and privacy

- `assessment.py::_assemble` invokes both address assessors. `_inventory_facts` projects field labels, provenance and disposition, never metadata operands; `_issues` projects owned codes/source references/spans. Issue codes must remain compatible with the frozen assessment schema.
- `compiler.py::compile_ipv4_objects` reparses source bytes and invokes `assess_addresses`; blocked item disposition prevents admitted candidates and propagates to dependencies. Candidate bodies do not copy source comments or UUIDs, render Jinja, or invent target UUIDs. Candidates remain offline/non-executable, not target-authorized writes.
- `services.py` and `schedules.py` have separate metadata paths and are intentionally unchanged. No evidence for those tables was established by this slice.
- Private original AST operands remain retained locally as before; privacy assertions cover projected output, issues/reprs and compiler candidate bodies, not erasure of the original source.

## TDD verification

Verification uses only synthetic fixtures and the existing `sidecar/.venv/bin/python -m pytest`; no installations or existing test edits.

1. Before production edits, new dedicated tests executed actual behavior: **25 failed, 22 passed**. Malformed color/comment/UUID tuples were incorrectly normalized; the invalid child also failed to block its parent. This initial exploratory guard included UUID arity, which is not a UUID-format check but is a compatibility change requiring correction before final freeze.
2. Initial guard: **47 passed in 0.16s**.
3. Expanded projection/compiler integration checks: **1 failed, 56 passed in 0.23s**. A newly invented `invalid_metadata` issue was not accepted by the frozen assessment schema; the projector rejected the document. This caught a real integration incompatibility; final validation must reuse an existing owned blocker code rather than broaden schema authority.

4. New UUID multioperand compatibility regressions executed before correcting the guard: **2 failed, 57 deselected in 0.14s** (address and group). Final correction limits validation to comment/color and uses existing `ambiguous_field_semantics`; UUID legacy accounting remains unchanged. Two exploratory UUID-invalid cases were removed from this new file and replaced by the two compatibility cases; no old test was edited.
5. Final dedicated command: `sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_address_metadata_validation.py` — **57 passed in 0.22s**. Includes boundaries 0/32/255/256, Unicode comments/non-ASCII color digits, empty versus missing operands, decoded escapes, oversized numeric inputs/leading zeroes, both IPv4 tables, duplicate/mutation/nested/material blockers, group propagation, actual compiler blocked-candidate reasons, valid/invalid projection privacy, and explicit unchanged IPv6 compatibility.
6. Final aggregate command: `sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration sidecar/src/ccie_sidecar/test_fmc.py` — **1672 passed in 26.45s**, no exclusions/skips reported (1664 feature tests plus 8 existing mock FMC tests).

Frozen SHA-256 fingerprints:

- `normalize.py`: `cb68c65d0bbd8104969b5435e39e05da913ec3c954499ba811bffe8cc65ba144`
- New test: `1c1fe0c49ec9d7469669de29cb9decb5e0878dad73349600ea47090de3959c5b`

Coordinator independently reran the frozen aggregate: **1672 passed in 26.42s**. Its Python reviewer reran the dedicated 57 cases with matching fingerprints and confirmed both review findings fixed. The subsequent independent static code/privacy review found no concrete regression in the scoped guard and new tests; it did not rerun tests or certify live appliance/target behavior.

No appliance/release certification is implied by pytest results. Main owns the progress ledger/handoff and independent review; this slice changes neither.
