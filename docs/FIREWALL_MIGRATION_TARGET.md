# T09 target read library — OFFLINE-MOCKED

## Boundary and freeze

This is a bounded first slice of Plan T09, not all target discovery or a certified target binding. Implementation candidate frozen for coordinator review after the targeted checks below. Only new `target.py`, `test_target.py`, and this document are owned. No settings/schema/worker/native/UI registration, old FMC helper changes, mutation executor, persisted manifest, approvals, or T12 receipts. No live access is authorized or performed. No origin, tenant, version, credentials, or lab permission was supplied.

Public construction: `TargetReadClient(TargetOrigin(...), EphemeralSecrets(...), domain_id=..., manager_id=...)`, used as a context manager. Public methods are `server_version`, `domains`, `cloud_managers`, `devices`, `ha_pairs`, `realms`, `realm_user_groups`, and `preflight(selected_device_ids_tuple)`, `device_subinterfaces(device_id)`, `security_zones()`, and `device_global_ipv4_static_routes(device_id)`, plus lifecycle methods. No public arbitrary request/path/body interface exists. Native must later authenticate/approve the exact origin, region, CA path, credentials and fixed domain context; these Python dataclasses cannot prove caller authority. Do not expose construction to agents, imported source/config/comments, or ordinary IPC. No actual vault resolver is implemented. Do not substitute legacy settings/environment config.

`ReadEvidence` holds private `_data` with an opaque repr: protected-evidence **candidate only**. It is not safe to serialize to ordinary DB JSON, events, logs, prompts, Ansible inventories or reports. Python underscore/repr suppression is not access control. No persistence is implemented. `EphemeralSecrets` and origins have opaque repr, no secure Python string erasure promise. Closing releases references and closes the Session; use `with` even on errors. No raw error URL, hostname, token, response body or transport exception is interpolated into owned errors. Callers must not log private state or suppressed exception context.

## Transport policy

- HTTPS exact canonical origin only, no userinfo/path/query/fragment; explicit cloud region from us/eu/apj/au/in/uae. No probing/fallback. Fixed code-owned cloud prefix and endpoint suffixes; manager UID is never inserted in the proxy path. Explicit domain UUID is validated before Session creation. No domain discovery/default selection.
- Owned fresh `requests.Session`, `trust_env=False`, no session-wide Basic auth, proxies, inherited headers or cookies. No netrc/environment/settings fallback. TLS certificate/hostname verification is always enabled, optionally using a native-approved absolute CA path; no global warning suppression or disabled verification. No custom adapter is installed.
- All calls stream and set `allow_redirects=False`, including authentication. Every 3xx fails closed and closes the Response, never forwarding credentials. Every owned Response closes in `finally`. Session closes with the context manager/`close`.
- Only mutation-shaped request is private blank-body POST `/api/fmc_platform/v1/auth/generatetoken`, with per-request Basic auth. GETs use `X-auth-access-token`. A GET 401 permits one reauthentication/replay per read, then stops. Cloud uses the supplied SCC bearer; 401 stops for credential action. No OAuth, refresh flow, auto-renewal or assumed token lifetime.
- 1 MiB decoded streamed bytes per response **before** JSON parsing; no `.json()`/`.content`. Duplicate keys, nonfinite values, invalid UTF-8/surrogates and depth >32 fail. Raw bodies remain private. Maximum 128 dispatched requests over the client lifetime, 120-second monotonic total budget, connect/read timeout at most 10 seconds each and half remaining budget. Deadline checked at dispatch, response receipt, each streamed chunk, JSON completion and retry waits. This is a cooperative synchronous deadline, not hard process cancellation: an in-progress requests socket read can finish at its bounded read timeout after the deadline. Native cancellation/process deadline remains integration work.
- Serial numeric paging: limit 25, at most 40 pages / 1000 items. Require candidate `items` list and `paging.count/offset/limit` exact integers; optional pages must agree. Construct offsets numerically, never inspect/follow server links. Reject short nonterminal pages, changed counts/offsets/limits, missing shapes, duplicate IDs (even identical), conflicts and ceilings. Empty `items` is complete only with explicit consistent count zero. This is a deliberately strict **candidate response contract**, not a claim all releases/cloud inventory supply these paging fields. Missing shapes block rather than adapting or claiming empty inventory.
- GET status 429/502/503/504 only: at most two retries, default waits 1 then 2 seconds. Valid Retry-After nonnegative seconds or timezone-bearing HTTP date honored for 429; malformed values use bounded default. Delays outside remaining deadline stop, never retry early. No retries of transport/TLS/timeouts, authentication POST, 400/403/404/500. A 404 is not classified unsupported. Private clock/wall/sleep fields permit deterministic tests, not agent-facing configuration. No universal vendor rate limit is asserted.

## Evidence and deliberate blockers

`PreflightEvidence` separates connected, inventory_complete, context_matches_inventory, target_binding_valid and feature_status. A cloud inventory can match an **explicit** manager UID/domain pair regardless of ordering. A missing/wrong pair blocks. Selected devices must exist in the complete candidate device inventory; no autochoose. Malformed inventory raises a fixed owned error, never emits ready/complete evidence.

On-prem domain field semantics are unconfirmed: even empty/multiple/known-looking domain JSON cannot establish context matching (None). Cloud tenant/token-account ownership and least GET permissions are also unverified. HA endpoint reads are collected but this slice cannot establish release-specific HA/standalone relationships, so preflight always includes an HA blocker after matching devices. **Every preflight keeps target_binding_valid=False and feature_status='unknown'.** No fake tenant sentinel, domain-first selection, version/license-derived entitlement/capacity, realm-object enforcement inference, or universal capabilities endpoint. Raw release/realm/group presence is not support certification. A connected read is not readiness. Later native evidence and exact release schema/HA/device contracts are required to remove these blockers.

## Provenance and unresolved vendor contracts

The supplied research brief, not a new web retrieval or live response, grounds these choices:

- Cisco FMC 7.6 REST quick start, printed pp. 27–29 / 35–37: [official PDF](https://www.cisco.com/c/en/us/td/docs/security/firepower/760/api/REST/secure_firewall_management_center_rest_api_quick_start_guide_760.pdf). Blank-body Basic token generation, token GET header, up-to-30-minute validity (not a guaranteed window). Its inconsistent 120/min versus 300 GET/min examples are not a universal policy; default 25/max 1000 are on-prem-guide-only observations, not cross-mode guarantees.
- Existing `fmc.py` source accepts auth 200/204 plus token header; this implementation retains that **candidate source behavior**, not a verified response-schema guarantee. `DOMAIN_UUID` is not used to select/validate context. `fmc.py` and `fmc_config.py` were read as source only, not imported/executed or used for configuration. Their persisted/env credentials, TLS defaults and generic mutation interface are intentionally not reused.
- [Domain operation reference](https://developer.cisco.com/docs/fmc-ansible/getalldomain/): does not establish the exact selected on-prem release response field contract here.
- Commercial cdFMC API **1.17.0** [getting started](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/getting-started/) and [authentication](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/authentication/): `https://api.{region}.security.cisco.com/firewall`, GET `/v1/inventory/managers?q=deviceType:CDFMC`, `items.uid` and `items.fmcDomainUid`; proxy `/v1/cdfmc` + FMC API path. SCC operator API token documented nonexpiring/revocable, not the one-hour UI token. Getting-started Edit Only versus authentication Read Only ambiguity remains unresolved, with no automatic privilege escalation. Tenant ownership/least-GET permission not certified.
- Named endpoint references under that cloud documentation base: [server version](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/get-all-server-version/), [devices](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/get-all-device/), [HA](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/get-all-ftdha-device-container/), [realms](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/get-all-realm/), [groups](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/get-all-realm-user-group/). These ground endpoint names, not on-prem release parity or feature entitlement.

No proprietary converter or GPL code copied. Only already-installed requests and stdlib used in production. No installs, builds, commits, DNS/HTTP, credential/manager/device/directory calls or protected API probes. Synthetic fixture hostnames and credentials only.

## T06/T09 minimal mapping inventory extension — OFFLINE only

Three named getters reuse the unchanged private `_config`/`_pages` transport:
`device_subinterfaces(device_id)`, `security_zones()`, and
`device_global_ipv4_static_routes(device_id)`. Device UUIDs are validated before
config dispatch or authentication; UUID syntax does not prove domain ownership.
No expanded/filter option, arbitrary endpoint interface, or physical-interface
getter is added. Zones are unfiltered, with no ROUTED assumption. Routes cover
only the GLOBAL Virtual Router when multi-VRF is enabled, not all VRFs.

Supplied official API profile **1.17.0** research (not newly fetched):
- [Subinterfaces](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/get-all-ftd-sub-interface/): GET `/v1/cdfmc/api/fmc_config/v1/domain/{domainUUID}/devices/devicerecords/{containerUUID}/subinterfaces`.
- [Security zones](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/get-all-security-zone-object/): GET `/v1/cdfmc/api/fmc_config/v1/domain/{domainUUID}/object/securityzones`.
- [Global IPv4 static routes](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/get-all-i-pv-4-static-route-model/): GET `/v1/cdfmc/api/fmc_config/v1/domain/{domainUUID}/devices/devicerecords/{containerUUID}/routing/ipv4staticroutes`.

All three document 200 object responses with items, links and paging
(count/limit/offset/pages), integer offset/limit and optional expanded. These
references establish no numeric defaults/bounds. Existing local 25/40/1000,
128-request and 120-second ceilings remain deliberately strict fail-closed
limits, not server guarantees. The existing transport supplies `/firewall/v1/cdfmc`;
getters supply only code-owned suffixes without duplicating that prefix.
On-prem uses existing candidate paths/auth behavior only; release parity remains
UNVALIDATED. No actual transport calls were made. Physical interfaces remain
deferred: [official reference](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/get-all-ftd-physical-interface/)
content was unavailable in the prior research; PUT/chassis behavior is not evidence.

Results are private, unexpanded candidate inventory, not mapping-complete or
complete-content reuse, ownership/capability/support/target-binding evidence or
approval. Native must later approve selection and the actual current release.
No source-to-target routed NONE, metric, status, default or compiler logic added.
Only this document, existing `target.py`, and new
`test_target_mapping_inventory.py` are owned for this extension; all existing
target tests and other helpers remain untouched. The new test module owns its
autouse socket/DNS denial and patches Session before construction.

Extension verification: initial collection failed from a relative test-helper
import; corrected before recording behavioral RED. Callable wrong-value stubs
then returned None instead of ReadEvidence (all six cloud/on-prem dispatch cases
failed at runtime); validation/paging/error tests also failed behaviorally.
The initial implemented dedicated run passed **84 tests**. Twelve additional
401/transport-error regression cases were added afterward; they are not claimed
as test-first RED evidence. Implementation and test candidate frozen before the
final dedicated and full-feature runs, whose actual results are reported to the
coordinator. Independent Python/security reviews remain next, not performed here.

## Coordinator mapping-inventory verification

The frozen extension passed **96 new tests** and the author's full run passed
**1940 in 47.05s**. The coordinator independently reran the exact full feature/
existing mock-FMC command: **1940 passed in 47.44s**. A separate Python reviewer
matched the freeze and passed **241 target tests** (145 unchanged plus 96 new),
with no introduced getter defect. Static security review found no new failure in
UUID-before-HTTP checks, fixed paths, bounded paging or private evidence handling.
The coordinator checked both implementation and new-test fingerprints.

Module-filtered standard-library tracing passed those 241 tests in 0.44s and
executed **391/405 target lines (96.54%)**. No branch, subprocess, actual network,
static-analyzer or target-release certification is implied; no report files were
created.

The Python review also identified an optional test-runner portability advisory:
new mapping tests import existing mocks from `test_target` and do not collect
under explicit `--import-mode=importlib`. `sidecar/pyproject.toml` configures
`testpaths = ["tests"]` and `pythonpath = ["src"]`, not that alternate mode;
the documented default-mode commands pass. This remains an advisory rather than
a getter/runtime defect. No tests, exclusions, configuration or dependencies were
changed to hide it, and no alternate-mode pass is claimed.

Physical interfaces, expanded/detail mapping, actual target versions, on-prem
parity, ownership/capability proof, target binding and all mutation authority
remain outside this extension. No customer or directory calls were made.

## Original transport verification record

Command from repo root: `sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_target.py --tb=short`.

- Initial real behavioral RED: **1 failed**, version read returned None from temporary stub instead of expected evidence (not a missing-module failure).
- First implemented transport/pager/preflight suite: **88 passed**. Most of this suite was expanded after implementation; this is not claimed as per-case test-first RED evidence.
- Boundary RED: **3 failed / 88 passed**, overflow float accepted, Unicode fixture and oversized valid Retry-After. Unicode fixture was subsequently corrected from an accidentally double-escaped literal to an actual JSON surrogate escape; the earlier Unicode failure is not valid production-bug evidence. Numeric overflow and early retry were genuine defects and fixed.
- Frozen targeted run: **101 passed in 0.16s**. Combined frozen feature folder + unchanged existing mocked FMC tests: **1538 passed in 23.83s** using the existing venv (same command, both paths supplied). These were implementer runs, not independent coordinator review. All target tests patch Session before construction and deny socket/DNS creation; response stubs forbid unbounded `.json()`/`.content`. No live/GUI/native/platform/feature certification follows.

Freeze is for coordinator main/security review; no subdelegation or independent review has been performed in this task. Full feature + existing mocked FMC regression runs follow only after this freeze; no full app build or real target smoke requested.
