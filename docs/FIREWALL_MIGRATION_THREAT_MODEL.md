# Firewall Migration — Threat Model and Admission Invariants

Date: 2026-12-02. T01/G1 design input, not certification. Companion documents: `FIREWALL_MIGRATION_CONTRACT.md` and `FIREWALL_MIGRATION_SUPPORT.md`.

The coding coordinator continues ready tasks automatically; this does not grant the product/coding agents unattended manager/device access. Controls below are requirements unless explicitly identified as tested.

## Assets

Source/derived configuration, topology, identities, addresses and even encrypted source secrets are sensitive. Credentials/tokens/private keys must not enter exports, ordinary logs/events, argv or generic agent memory. Integrity includes denied traffic, identity/inspection predicates, NAT order/exemptions, defaults, forwarding and precedence—not just successful API calls. Plans, target bindings, approvals, receipts and evidence must remain attributable to exact project/revision/attempt.

## Trust boundaries

| Boundary | Untrusted input | Required control | Evidence status |
|---|---|---|---|
| Import→parser | Text, comments, names, unknown syntax | Bounded loss-aware parse/spans/dispositions; no execution, executable selection or origin inference | Parser pending |
| Files→storage | Paths, IDs, symlinks/reparse points, crashes | Trusted owned root, regular-file/ownership checks, OS permissions, source/derived encryption, atomic publication/recovery | Existing patterns identified; feature pending |
| UI/agent→native authority | Scope, answers, supplied approval records | Backend-owned immutable decisions, expected revision/digest/action/target; closed inputs | T01.1 shape checks tested, actual authority pending |
| Worker→supervisor | Events/references/counters/completion/mutation intent | Owned process/run/attempt/generation, bounded protocol/legal transitions, fresh durable ack | Event shape tested; stateful supervisor pending |
| Plan→manager | Resolved refs, operations, responses/pending changes | Fixed operations, scope, TLS/origin, ownership, preconditions/readback and durable reconciliation | Executor pending |
| Package→runner | Editable package, environment/dependencies | Reviewed bindings/hashes, tested pinned runtime, explicit action, protected secrets, durable receipts | Pending; OS owner can edit scripts |
| Local→remote LLM/runner | Prompts, tool results/history/diagnostics/files | Default local; actual destination/content disclosure and approval; no later egress bypass | Agent/remote runner pending |

A schema-valid approval/ack is inert data, not proof of a trusted issuer, active authority or existing artifact. Native ownership/hash/revision lookup and stateful admission are still required.

## Admission invariants

1. **Two-stage review:** conversion covers source/selected features/semantic mappings/dependencies; a separate manifest covers exact destination/capabilities/reuse/preconditions. Semantic destination differences require conversion reapproval.
2. **Explicit effects:** manager staging, target preparation, assignment, deployment and cleanup are distinct reviewed actions/effects. Feature selection is not write approval. No out-of-scope writes; unselected never means delete.
3. **No weakening:** missing group members, unknown predicates, absent NAT exemptions, identity/inspection dependencies and unsupported fields never become `any`, disappear or inherit guessed defaults. Partial scope is traffic-safe, not merely reference-complete.
4. **Reuse needs evidence:** verify content/type/domain/scope/behavior, not names. Retain IDs/readback. No overwrite of conflicting names or deletion of reused/externally referenced resources.
5. **Enforce identity:** group names/event receipt are not proof. Correct groups/live mappings/unknown-stale users/address reuse/multiuser-NAT behavior need verification; no automatic IP-only fallback.
6. **Inspection differences stay labeled:** accepting a replacement does not make it 1:1. Retain residual differences and evidence requirements.
7. **Durable write boundary:** record intent and receive native ack before dispatch; record result/readback before advancing. Standalone Ansible needs equivalent durability. Lost result is unknown, not safe replay.
8. **Cancellation is not rollback:** stop future work, preserve uncertain accepted/in-flight tasks and reconcile. HTTP202, stream closure or model text cannot prove deployment completion.
9. **No invented transaction isolation:** inspect pending changes/dependency groups/active jobs, re-read before deploy, use version controls only as documented. Local locks do not exclude other admins/playbooks.
10. **Restore is not approval:** app restart, coding-context compaction or imported receipts restore state, not authority. Revalidate ownership/bindings/attempts and uncertain outcomes; never auto-deploy on restart.
11. **Independent evidence:** generated tests supplement operator-authored critical expectations plus readback/live tests. No logs/hits is not deny proof. Line coverage is not traffic equivalence.
12. **No escape hatch:** migration agent gets narrow typed tools, not arbitrary FMC/HTTP clients, endpoints/bodies, shells or generic IaC apply. Existing separate admin tools are outside this workflow's boundary.

## Data, egress and canonicalization

- Use verified vault/AEAD primitives; DB keyring bytes are not assumed encrypted. Existing `vault/aead.rs:26–59` seal/open are whole-buffer AES-256-GCM, not streaming or application size enforcement; ciphertext adds a 12-byte nonce and 16-byte tag. Bound plaintext/ciphertext before read/allocation, account for copies, and bind workspace/revision/artifact role/version in unambiguous AAD. Keep native key access operation-scoped (`VaultLock::with_key` pattern); never expose keys through IPC. Existing secret kinds contain no migration data-key kind: use an appropriate native envelope-key boundary or explicitly reviewed dedicated kind, not a silently repurposed credential. Locking does not retroactively erase copied keys; define cancellation/rechecks. Define artifact envelope/version/size/key lifecycle; require unlock and fail closed on altered ciphertext/wrong key.
- Derived models/manifests/reports/rejection paths are sensitive. Default exclusion from RAG, context graph, lessons, second-brain source capture, telemetry and crash payloads. Coordinator records contain status/IDs/pointers, not real configurations.
- Errors use owned codes/messages; no source fields, validator values/paths, raw manager errors or tracebacks in ordinary channels. Protected diagnostics require separate explicit handling.
- Remote LLM processing is optional. Consent binds destination/content classes; tool results/history must not bypass it. Manager connectivity permission is separate from LLM/runner disclosure.
- Validate approved origin/tenant/domain/device relationships and TLS/CA; prohibit credential forwarding to unapproved redirects. Never derive URLs from imported comments/model prose.
- Python is the canonical JSON-byte producer. Native/UI consumers hash exact approved canonical bytes, not independently reserialize Python float/key-order behavior. Shared vectors verify this; claimed hashes still need owned-artifact lookup.
- Control frames retain a small fixed bound. Larger conversion/manifest artifacts have explicit per-kind caps and owned references, never inline control payloads. The explicit API document kind—not a nested claimed kind—chooses the allowed limit. Caps are not RSS/performance certification; include parser/validation/copy costs in measurements. No truncation to fit.
- External originals remain user-owned. Project deletion removes only documented owned files/references, not originals/backups/manager resources. No forensic SSD erase promise.

## Platform/process/build boundaries

- Trusted packaged/dev interpreter, isolated neutral cwd and minimal environment/descriptors. Imported directories cannot supply modules/plugins or executable paths.
- Verify each OS. Existing Unix descriptors do not establish Windows reparse/ACL behavior; POSIX mode bits are not Windows protection. No silent platform security downgrade.
- Ansible controller is separately verified; Windows WSL is explicitly selected/configured. Use validated argv/path translation, no shell interpolation or automatic installs/cloud uploads. Imported names/comments/values must remain literal data through YAML and Ansible/Jinja processing: YAML quoting alone is not proof against template lookup/execution. T13 must verify the pinned controller/collection data path with isolated canary tests and no unintended command or lookup execution.
- Migration UI/reports must render source-derived strings as inert text, not active HTML/Markdown, executable script data, remote images or source-selected schema URLs. Local-only processing includes no automatic renderer/network fetch caused by imported text. T11/T13 need no-egress/injection regressions; explicit trusted documentation links are distinct from arbitrary imported markup.
- No credentials in argv/persistent inventories. Use protected native-owned runtime channels; design a protected bridge before enabling a runner that cannot meet this.
- Serialize app builds; inspect output ownership/free space, retain small evidence, stop owned test processes and remove only owned generated outputs. No broad project/cache/target deletion.

## Frozen native artifact boundary for T02

These are implementation requirements, not a claim of working storage:

- **Private root and ownership:** native code chooses the project root and opaque artifact names. Project/owner/artifact IDs and role/version resolve through native-owned metadata; callers cannot supply output paths or choose another project's encryption context. Artifacts are immutable. Source snapshots can be shared by later revisions by referencing their original immutable owner, not silently rebinding ciphertext to the current revision.
- **Key seam:** prefer operation-scoped native access to the existing unlocked envelope key, with migration-specific AAD domain separation. Persist the exact envelope/key-version reference rather than assuming whichever vault is currently active. Do not expose/copy the key into IPC/worker requests or overload a credential kind. If a separate data key is actually required, its kind/lifecycle must receive explicit design review first. Locked vault means protected reads/writes unavailable, not plaintext fallback. T02 integration must prevent envelope/key deletion or replacement from silently stranding referenced artifacts: check references before touching key material and block unsupported destructive operations. Do not build a speculative rekey framework; any future safe rekey must verify complete data migration/atomic reference publication before retiring old keys.
- **Envelope v1:** 8-byte magic `TFWMIG01`, followed by a little-endian unsigned 64-bit plaintext length, followed by existing `aead::seal` output (12-byte nonce, ciphertext, 16-byte tag). Total length is plaintext length plus 44 bytes; checked arithmetic and actual regular-file length must agree. No unknown-version fallback. Header is authenticated along with context.
- **AAD:** domain prefix `terminai/firewall-migration/artifact/v1` plus an unambiguous versioned encoding of project ID, owner kind/ID, artifact ID, artifact format/version and the header. Freeze exact native encoding/vectors in T02 tests; do not concatenate variable strings without lengths or accept context from ciphertext as authority. Read must use expected native-owned context.
- **Size policy:** enforce a maximum before reads/allocation and recheck actual bytes. Control JSON remains64KiB; conversion/manifest documents remain128MiB. Initial protected source/data artifacts have a hard256MiB absolute ceiling, with stricter parser/model-role caps still applying. Metadata's byte_length is not permission to bypass a role limit. Whole-buffer AEAD/JSON copies and peak RSS remain measured acceptance work, not guaranteed performance.
- **Publication:** encrypt in memory before filesystem staging; no plaintext temporary file. Create private owned staging exclusively, sync, publish atomically without replacing a prior artifact, then commit a short metadata transaction. Verify any existing final artifact rather than overwrite it. Recover file/DB orphans after interruption. Unix and Windows must each satisfy the private-root/no-follow-or-reparse/atomicity requirements; unsupported safety checks fail closed, not best-effort silent downgrade.
- **Retention:** project deletion never follows caller paths, removes external originals/backups or mutates manager resources. Reject/defer deletion while an owned job or uncertain manager operation still needs receipts/artifacts. Retain enough evidence for reconciliation; no SSD secure-erase promise.
- **Output/errors:** record only bounded opaque IDs, role/version, lengths/hashes and owned status/error codes in ordinary metadata/events. Sensitive names/bodies and raw diagnostics stay in protected artifacts. Exporting readable configuration is an explicit separately reviewed user action, never a default side effect of import.

## Planned abuse/regression cases

Requirements below are not claims that the tests already exist.

| Case | Failure to prevent | Tasks |
|---|---|---|
| Source comments contain commands/tool instructions | Execution or altered model/tool authority | T04,T17 |
| Duplicate keys/unknown fields/bool counters/oversized frames | Ambiguous or unbounded interpretation | T01,T03 |
| Valid-looking approval, wrong issuer/action/hash/target | Unauthorized mutation | T10,T12,T15 |
| Old worker response after retry/revision change | Stale result or ack wins | T02,T03 |
| Traversal/reparse swap/wrong AAD/partial commit | External reads/plaintext leak/false completion | T02,T14 |
| Exclude earlier deny/NAT exemption/identity/inspection | Broader retained effective policy | T06–T11 |
| Same-name wrong group/object/domain | Wrong access or resource overwrite | T05,T08–T10 |
| Accepted create then crash before receipt | Duplicate replay/untracked mutation | T03,T12–T14 |
| Other admin's shared/pending change | Expanded unintended deployment | T10,T15 |
| Stale/unknown identity, reused IP, multiuser NAT | Identity restriction becomes broader | T08,T16 |
| Modified/unbound/resumed package | Out-of-scope writes/blind replay | T13,T14 |
| Later provider/tool result after local-only review | Unapproved source disclosure | T17,T20 |
| Disk full or cleanup targets pre-existing build | Data loss/false successful verification | T02,T19,coordinator |

## G1 status and residual risks

Core model/protocol reviews and verified fixes, exact-byte hash tests and independent threat/artifact-design review are complete. The coordinator accepted offline G1 contract/design freeze for parser/storage component work. No runtime receiver or manager/identity/OS path is certified. Shared Python model validation and Rust/TypeScript byte-hash agreement do not replace receive-side typed/negative validation at T03/T11, nor role-payload/ownership/authority/stateful checks before execution. This document is a reviewed requirement set, not evidence that the future controls are implemented.

No guarantee against a compromised OS/native application, machine owner editing a playbook or independent manager administrator. The workflow cannot transactionally undo unrelated work, restore sessions by deleting objects, make different vendor inspection engines identical, or prove all possible traffic from samples. These controls reduce accidental/model-induced mistakes; platform permissions and recovery access remain essential.
