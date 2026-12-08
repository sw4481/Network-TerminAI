# Firewall Migration — Reuse, Compatibility and Support

Updated: 2026-12-02. Baseline: `a2368db0`, branch `feat/firewall-migration`.

**Status:** T00 decision record. No conversion, manager authentication, deployment, identity enforcement or platform path is certified. Target-independent contracts may proceed; target-specific implementation and support remain gated.

## TerminAI reuse

| Current source | Reuse | Boundary |
|---|---|---|
| `src-tauri/src/courses/worker.rs:194`, `:899`, `:1171` | Bounded identity-bound request/response, strict schemas, attempt validation | Private/course-specific; migration needs streaming and durable mutation acknowledgements. |
| `sidecar/src/ccie_sidecar/courses/worker.py:24`, `:58` | ID/attempt checks, reject bool attempts, duplicate keys and nonstandard constants | Do not invoke course/provider operations for firewall conversion. |
| `src-tauri/src/courses/worker.rs:47`, `:1420` | Owned child cancellation, deadlines and process cleanup | Verify each platform; not a manager rollback or sandbox. |
| `src-tauri/src/courses/jobs.rs:21`, `:116`, `:126` | Persist attempt-owned receipts, reject stale publication | No reuse of course tables or mutable approval flags. |
| `src-tauri/src/courses/runtime.rs:15`, `:48` | Owned local operation slot and startup recovery | App lock cannot exclude other manager admins/playbooks. |
| `src-tauri/src/courses/artifacts.rs:8`, `:48`, `:90` | Content addressing, regular/no-follow descriptors, atomic publication, read verification | Unix-only, 256 MiB cap, not encrypted storage or a Windows drop-in. |
| `src-tauri/src/courses/worker.rs:961`, `:1047`, `:1115` | Trusted cwd/environment/descriptors, fresh sequence-bound authorization | Adapt narrow patterns, not arbitrary executable selection from imported data. |
| `docs/COURSES_API_CONTRACT.md:18`, `:54`, `:163` | Immutable revisions and expected-revision approvals | Contract is not independent SQL implementation proof. |
| Existing `fmc.py`/settings, vault/AEAD, fanout events, menu/tab/Monaco/reports | Existing surfaces and safety primitives | FMC client is currently on-prem-only; plaintext config, risk labels and TLS defaults do not satisfy migration security. |

Courses is implemented on newer main, correcting the historical plan. Latest observed migration is `V0109__course_lesson_reviews.sql`; V0110 is candidate only and must be rechecked. Pure contracts require no migration.

## Cisco Migration Tool

Use the supported external workflow for assessment/comparison where helpful. No supported embeddable/headless end-to-end conversion contract or suitable redistribution rights were established. No GUI scraping, private API probing, binary unpacking or proprietary code copying.

Documented pre/post report-download URLs are not evidence of a supported conversion SDK or stable semantic import model. User-based access rules are unsupported; the tool alone cannot satisfy mandatory AD-backed identity. Unsupported source behavior must remain accounted for, not silently dropped/disabled in a certified conversion.

Free pricing is not an embedding/redistribution grant. Exact EULA/OEM/SDK rights must be reviewed before any such integration. No proprietary Cisco software is included.

## Cisco Ansible candidate

| Property | Verified public evidence |
|---|---|
| Collection | `cisco.fmcansible` |
| Stable version/tag | `1.1.1` / `v1.1.1` |
| Immutable commit | `ab6c36225592c40db849e59b499c9a44e31549e4` |
| Release | 2026-08-13T13:01:46Z; not draft/prerelease |
| Controller minimum | `requires_ansible >=2.16.0` |
| Dependencies | `ansible.netcommon >=8.5.2`, `ansible.utils >=5.1.2` |
| Python minimum | Not established from inspected manifest/runtime/README |
| License | GPL version 3; no project-specific or-later grant inferred |
| cdFMC auth | `ansible_httpapi_cdfmc=True`, runtime bearer via `ansible_httpapi_token`; username/password unnecessary |
| TLS example | SSL and certificate validation enabled |
| Manager claims | README testing through FMC 7.6/10.0; operations still depend on actual target API |

**Decision:** operator-installed pinned collection 1.1.1 is an acceptance candidate, not certified support. Native mode requires no Ansible/WSL. No bundling/copying without licensing review; subprocess separation is not legal clearance. Dependency ranges are not a frozen controller environment; resolve/pin/test exact compatible dependencies before runnable export.

Prior public-main inspection found single-object comparisons, bulk limitations and nonpredictive check-mode behavior. This release identity check did not re-audit those code paths at the tag. Revalidate before executor acceptance; never equate `--check` with a semantic diff/no-write guarantee for arbitrary playbooks, or blindly replay uncertain creates.

## Proposed target matrix — none certified

| Area | Candidate/prerequisite | Status |
|---|---|---|
| FortiOS | Unencrypted text; assess 7.4/7.6 families as initial candidates, exact build/default fixtures required | No version/feature certified |
| cdFMC | User-accessible tenant, explicit region/origin/domain and discovered capabilities | Access confirmed, not connected |
| FTD | Existing registered routed standalone or active/standby; exact model/release/license/capacity | Lab/version unconfirmed |
| On-prem FMC | Existing client plus separate manager/FTD certification | Planned, no live evidence |
| AD identity | Existing supported realm/groups/live user-to-IP source, mappings/trust/licenses | Mandatory enforcement lab unconfirmed |
| Interfaces/routes/ACP/NAT/inspection | Per-feature supported subset, selected scope, side effects/semantics | No translation or API writes yet |
| Native platforms | Windows/macOS/Linux with no external runner dependency | Not tested |
| Ansible | Candidate above on supported Linux/macOS controller or Windows WSL | Not installed/run |
| Private runner | Explicit later trust/data-transfer design | Not a launch prerequisite |

No identity fallback to IP-only. Realm/group model/GET APIs do not establish AD account provisioning, FSSO session import or ISE provisioning. Existing target identity must be verified compatible with selected policy enforcement.

## Source-service grammar evidence for T05 follow-up

A public Fortinet Community TSagent tip gives `set tcp-portrange 80:1024-19999 80:40000-65535 443:1024-19999 443:40000-65535` and explains destination80/443 with those source ranges. This supports destination:source ordering for the demonstrated syntax, not every release/default. [Public example](https://community.fortinet.com/fortigate-3/technical-tip-allow-terminal-server-or-citrix-system-update-traffic-in-tsagent-deployments-96422).

FortiGate administration documentation describes `tcp-portrange` as destination ranges; the exact omitted source-range/port-zero/default semantics were not established by this bounded lookup. Do not import FortiSwitch or FortiSOAR defaults as FortiGate proof. Preserve explicit ranges; unsupported/unknown defaults require release-grounded evidence or an explicit source-bound operator answer, not a guessed `any`. This is research for later service normalization, not implemented service support.

## Target gates

Before target implementation: verify auth/origins/domain/device scope, TLS/token lifecycle, exact feature APIs/identity semantics, capabilities/licenses, ownership/equality/paging/capacity, side effects, pending dependencies/selective deploy and async tasks. Device/user filters and timestamps are not author-isolated transactions.

**G0 offline disposition:** enough evidence for target-independent contracts, not manager access or support claims. Missing mandatory APIs block affected target work; missing labs block certification. G1 requires strict shared contract/threat review. G3/live work requires separate access approval, target-specific checks, native/Ansible parity, durable receipts, unknown-outcome reconciliation and recovery. Read-only approval never authorizes writes/deploy.

## Evidence

- [Release](https://github.com/CiscoDevNet/FMCAnsible/releases/tag/v1.1.1) / [metadata](https://api.github.com/repos/CiscoDevNet/FMCAnsible/releases/tags/v1.1.1)
- [Immutable manifest](https://github.com/CiscoDevNet/FMCAnsible/blob/ab6c36225592c40db849e59b499c9a44e31549e4/galaxy.yml)
- [Immutable runtime](https://github.com/CiscoDevNet/FMCAnsible/blob/ab6c36225592c40db849e59b499c9a44e31549e4/meta/runtime.yml)
- [Immutable README](https://github.com/CiscoDevNet/FMCAnsible/blob/ab6c36225592c40db849e59b499c9a44e31549e4/README.md)
- [Immutable license](https://github.com/CiscoDevNet/FMCAnsible/blob/ab6c36225592c40db849e59b499c9a44e31549e4/LICENSE)
- [Migration limitations](https://www.cisco.com/c/en/us/td/docs/security/firepower/migration-tool/migration-guide-fortinet/fortinet-to-threat-defense-with-migration-tool/m-getting-started-with-the-secure-firewall-migration-tool.html)
- [Migration workflow/report interfaces](https://www.cisco.com/c/en/us/td/docs/security/firepower/migration-tool/migration-guide-fortinet/fortinet-to-threat-defense-with-migration-tool/m-fortinet-to-threat-defense-migration-workflow.html)
- [Realm](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/realm/) / [groups](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/get-all-realm-user-group/)
- [Pending changes](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/get-pending-changes/) / [dependencies](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/get-deployable-device/) / [deploy](https://developer.cisco.com/docs/cisco-security-cloud-control-firewall-manager/create-deployment-request/)

Release metadata was checked read-only during T00; identity/deploy links are prior planning feasibility pointers, not newly executed tests. No installs, manager connections or vendor code copies performed.
