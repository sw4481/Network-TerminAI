# Private one-shot analysis protocol

T03.2 · private analysis version 1 · **not execution protocol v1**. Python modules are `ccie_sidecar.firewall_migration.analysis_protocol` and `analysis_worker`. Parser, assessment/core model files and execution schemas are unchanged. The sole approved shared-assessor change is the selected-context witness guard in `normalize._inputs`, described below; its signature is unchanged.

This worker discovers or assesses **one original plaintext source** using private stdin/stdout, then exits. It has no source manager, file lookup, key/vault access, plaintext tempfiles, provider/network/LLM tools, DB/job supervisor, deployment executor or native artifact publication authority. Native owns durable job metadata, encrypted artifacts, process supervision, cancellation, ownership and later source-snapshot construction.

## Launch and transport

Use an already-installed trusted runtime/package:

```text
<trusted-python> -I -B -u -m ccie_sidecar.firewall_migration.analysis_worker
```

There are no additional CLI arguments. Source/config/paths/credentials must not be placed in argv or environment. Native must use a nonsecret environment allowlist and private pipes, not a terminal. `-I` ignores untrusted cwd/PYTHONPATH injection but is not environment-secret removal; the native allowlist is still required. `-B` prevents bytecode writes; `-u` avoids extra buffering. The worker rejects TTY stdin/stdout and extra argv. No dependency installation, guessed interpreter or PYTHONPATH fallback is performed.

The installed development `.venv` passed an actual isolated import probe and all subprocess tests. Release packaging must independently include these modules, existing parser/assessors, bundled JSON schemas, `jsonschema` and its dependencies in the trusted isolated Python environment. No packaged-app build, Windows/Linux runtime certification, WSL behavior or native process controller is claimed. Python failures before the module can execute, such as the module itself being unavailable, remain interpreter/native startup failures; native must bound/sanitize captured startup stderr and must not send source before validated ready.

### Exact 13-byte header

Every record is **13 bytes of header followed by exactly its payload**:

| Bytes | Meaning |
|---|---|
| 0–3 | ASCII `FWA1` (`46 57 41 31`) |
| 4 | ASCII `J` (`4a`) or `B` (`42`) |
| 5–12 | unsigned 64-bit **big-endian** payload byte length |
| 13 onward | exactly that many bytes |

No newline delimiters, whitespace separators, NDJSON fallback, resynchronization scan or native-endian integers exist. `J` is UTF-8 JSON control, at most **65,536 bytes**. `B` is opaque binary in the one expected phase; its length must equal the native-announced plaintext length and obey the role cap **before any body read/allocation**.

Fixed payload ceilings:

- original source: **268,435,412 bytes**, exactly this value, not a rounded 256 MiB;
- analysis inputs: **134,217,728 bytes**;
- output: **134,217,728 bytes**;
- each JSON control: **65,536 bytes**.

Refs' `sha256` and `byte_length` describe the **actual plaintext bytes sent in B**, never the encrypted-container hash/length. Python does not decrypt or detect every possible encryption representation; native must supply the correct protected role's plaintext. The worker verifies exact received bytes against the announced plaintext length/hash.

Read/write loops handle partial transfers in chunks no larger than 65,536 bytes. Truncated/extra/unsolicited frames or wrong-phase record kinds reject. Whole source/input/output bodies are still held in memory; bounded chunk I/O is not streaming normalization or a memory/performance guarantee.

## Closed control envelope

Every control has exactly these **10 root properties**:

```text
version, kind, project_id, snapshot_id, job_id, process_token,
attempt, generation, sequence, payload
```

The eight common fields are all except `kind`/`payload`. There are no `gen`/`seq` aliases, revision/run IDs or free-text diagnostics. `version` is exact integer 1. `attempt` and `generation` are exact integers 1–2,147,483,647. Sequence is direction-local and fixed below. Booleans/floats are not integers. Project/snapshot/job/process and artifact IDs use ASCII `[A-Za-z0-9_-]`, length 1–128; they are opaque IDs, not paths. SHA-256 values are 64 lowercase hex characters.

`process_token` is **correlation, not authentication**. Native must compare all expected identity fields against its durable process/job binding and trust its executable/pipe ownership, not a token echoed by an arbitrary process.

### Native first control: hello, sequence 0

```json
{
  "version": 1,
  "kind": "hello",
  "project_id": "project",
  "snapshot_id": "snapshot",
  "job_id": "job",
  "process_token": "opaque_process",
  "attempt": 1,
  "generation": 1,
  "sequence": 0,
  "payload": {
    "purpose": "discover",
    "source": {
      "artifact_id": "source_in",
      "sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
      "byte_length": 3
    },
    "analysis_inputs": null,
    "output_slot": {"artifact_id": "output_slot", "format": "source_inventory"}
  }
}
```

`purpose` is exactly `discover` or `analyze`. Each nonnull ref has exactly `artifact_id`, `sha256`, `byte_length`. Output slot has exactly `artifact_id`, `format` and is native-preallocated; Python never chooses another ID/path. Output ID must differ from the source and analysis-input IDs.

- `discover`: `analysis_inputs` must be null; output format must be `source_inventory`.
- `analyze`: `analysis_inputs` must be a bounded ref; output format must be `source_assessment`.

The snapshot/job metadata already exists durably in native code. A supplied `snapshot_id` is not a claim that Python has created a complete core `SourceSnapshot`.

### Worker controls

All echo the seven nonsequence common identity/version fields exactly. No progress messages are implemented.

| kind | sequence | exact payload |
|---|---:|---|
| `ready` | 0 | `{}` |
| `output` | 1 | `artifact_id`, `format`, `byte_length` (1–134,217,728), `sha256` |
| `completed` | 2 | `result_sha256` |
| `error` | 1 | `code` only |

Error codes are exactly `invalid_protocol`, `source_hash_mismatch`, `inputs_hash_mismatch`, `invalid_source`, `invalid_analysis_inputs`, `analysis_failed`, `output_limit`. These are safe classifications, not vendor/API/error text. Known-hello failures before output generally produce ready0/error1 and nonzero exit. Invalid preidentity hello/framing can exit nonzero with no echo. Once output transmission starts, a partial/broken output pipe cannot safely be repaired with another record; native must detect truncation/missing completion/nonzero exit. There is no claim every OS I/O failure can deliver a final error.

Worker-generated application stderr is empty: no source/traceback/raw exception text is printed. The entrypoint explicitly flushes successful frames and exits without interpreter-teardown BrokenPipe diagnostics. Native still owns bounded stderr draining and startup-error sanitization.

At most **3 worker J frames** are emitted: maximum control framing+payload budget **196,647 bytes** (`3 × (13 + 65,536)`). There is exactly one successful output B frame. The B body is never printed as an unframed log.

## One-shot state machine and EOF

```text
Native: J hello0
Worker: J ready0 (flushed before reading source)
Native: B original source
Native: B analysis_inputs  [analyze only]
Native: close stdin / EOF
Worker: validate input hashes, parse original, discover/analyze
Worker: J output1
Worker: B canonical output bytes
Worker: J completed2
Worker: exit 0
```

Native should wait for and validate ready identity before disclosing source. Expected B frames may already be queued by a test transport, but the worker emits ready first and consumes frames only in the fixed phases. **Native must close stdin after expected input**, because the worker requires EOF before parsing/producing output. Any trailing byte, including a newline, replayed hello, cancel JSON or extra empty B record rejects. Every execution/mutation message is unsupported.

Native cancellation must kill and reap the owned process/process tree. There is no stdin cancel request while the parser/assessors are busy, heartbeat responsiveness promise, process registry, Windows Job Object or DB supervisor here. Native must validate all identity/sequence/slot/role/length/hash/completion/EOF/exit facts before publishing; an output announcement or completed JSON by itself is insufficient.

## Discover body: source_inventory / source_discovery v1

Python parses the actual original source bytes, then uses the existing inventory locator without a dummy selected VDOM. The closed JSON body has exactly:

```text
version=1, kind=source_discovery, source_sha256, source_byte_length,
declared_version, declared_build, completeness=unknown,
contexts, tables, feature_counts, safe_issues,
assessment_only=true, execution_admitted=false,
effective_resolved=false, absolute_resolved=false
```

- `contexts`: explicit root global wrappers and explicit root-VDOM edit witnesses, each with logical `id`, `kind` (`global`/`vdom`), `display_label` (null for global), `key_sha256` (null for global), original byte/line `span`. VDOM display labels are bounded and **sensitive body data**, needed by private UI selection; they are never emitted in ordinary controls/events/diagnostics or approved for LLM context. Duplicate names are preserved as distinct witnesses, not silently deduplicated.
- `tables`: logical `table_id`, `scope_kind` (`global`/`vdom`/`unresolved`), related `context_id` or null, known `feature` or null, finite `table_class`, direct `entry_count`/`statement_count`, original span. No raw table names/paths, unrelated object names or operands are copied. Table classes are `scope_wrapper`, `ipv4_address`, `ipv4_group`, `ipv6_address`, `ipv6_group`, `service_custom`, `service_group`, `schedule_recurring`, `schedule_onetime`, `schedule_group`, `other`.
- `feature_counts`: all eight frozen feature IDs, in frozen order, with table/entry counts. These count inventory records, not supported/effective/converted rules. Direct table edits include scope wrapper entries; feature-entry counts use the existing non-wrapper edit inventory. Nested tables can contribute their own records. Schedules retain dependency classes, not a ninth checkbox.
- `safe_issues`: sorted subset of `source_completeness_unknown`, `source_version_unknown`, `source_scope_unresolved`, `source_semantics_unassessed`, `duplicate_context_label`. Unknown completeness and unassessed semantics are always explicit.

Global/VDOM contexts require explicit source evidence. Fully unscoped/empty exports never become root/global by default. Related display labels can themselves contain sensitive strings; the body is not universally secret-free. Unknown/unselected item names, user-local/VPN passwords/tokens, metadata operands, raw comments and other source values are not echoed.

This is **not** a core source_snapshot document: no fabricated inventory/revision references, completeness certificate or artifact existence claim appears. Native may publish the inventory in its owned slot and only then construct its core snapshot under native-owned rules.

## Analyze input artifact: analysis_inputs v1

The separate closed input JSON has exactly six properties:

```text
version=1, kind=analysis_inputs, source_sha256,
selected_context, scope, component_decisions
```

`selected_context` is the existing explicit global/VDOM `SourceScope` projection (`kind`, `vdom`); it never defaults to root. `scope` is the unchanged frozen eight-feature selection document. `component_decisions` has exactly `ipv4_addresses`, `ipv6_addresses`, `protocol_services`, `schedules`; each is null or the existing bounded source-bound typed answer bucket from `assessment.py` (`source_sha256`, tagged `answers` with logical answer IDs).

There is no user schema/limit/registry, URL/path, source text or compiled target body. The protocol directly reuses the assessment's fixed local definitions/decoder and core strict JSON/canonical helpers; no core or assessment file was modified. Control remains 64 KiB while this role uses the fixed 128 MiB artifact cap. Existing Python answer projections can be taken from the corresponding draft component and encoded with `canonical_analysis_inputs`; no independent Rust/TypeScript model canonicalizer is introduced.

The inputs loader validates closed structure, strict JSON/types, source bindings, answer IDs and duplicate answer IDs. Actual source-item/default/override semantics are checked when the child builds the assessment from the original parse. For example, structurally valid answers referring to nonexistent source items are not permission to create them; actual analysis rejects them.

After both private B hashes/lengths and EOF pass, analysis parses **original source bytes**, never a normalized source substitute. It checks inputs source SHA against those actual bytes, decodes fixed typed decision containers and calls `build_assessment` plus `canonical_assessment_bytes`. The full protocol-service assessor is included; the old transport-only helper is not accidentally substituted. All draft readonly/effective/absolute flags remain fixed.

Context selection is checked against the original parse: a missing explicit VDOM/global selection rejects when explicit contexts exist, unless actual unscoped data tables plus a source-bound binding supply that context. The VDOM wrapper alone is not unscoped data. Fully unscoped sources may instead remain readonly unresolved drafts/questions. Names compare exactly and their decoded UTF-8 key digest is tied to the actual parsed label; no family/global/root fallback is introduced. The shared `normalize._inputs` guard additionally rejects more than one explicit witness for the **selected** VDOM across any root VDOM wrappers, or more than one selected root-global wrapper. Source-bound unscoped bindings cannot disambiguate those explicit duplicates. Unrelated duplicate labels/global wrappers do not block a different uniquely selected context. This one shared guard covers direct assessors and `build_assessment`, not just this subprocess; it raises owned `ambiguous_source_context`, mapped by the worker's existing path to `invalid_analysis_inputs` with no output B. There is no API or wire/schema expansion. Operator answer provenance, appliance identity, native ownership and later execution approval are still separate trust gates.

## Frozen framing goldens

Header+body for transport-only examples (the `{}` J payload is intentionally not a valid control document):

```text
J payload {}:
465741314a00000000000000027b7d

B payload abc:
46574131420000000000000003616263
```

The valid hello above, compacted with the Python canonical profile, is exactly **421 bytes**. Its header is:

```text
465741314a00000000000001a5
```

Exact canonical UTF-8 hello payload, pinned in the new tests:

```json
{"attempt":1,"generation":1,"job_id":"job","kind":"hello","payload":{"analysis_inputs":null,"output_slot":{"artifact_id":"output_slot","format":"source_inventory"},"purpose":"discover","source":{"artifact_id":"source_in","byte_length":3,"sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}},"process_token":"opaque_process","project_id":"project","sequence":0,"snapshot_id":"snapshot","version":1}
```

Controls accept valid strict JSON regardless of whitespace/key order; output model bytes must remain the actual Python-produced canonical bytes. Native must hash/store those bytes without reserializing. The transport header is not an artifact envelope or an authentication tag.

## Verification and limits

Installed-environment isolation probe succeeded before implementation:

```text
sidecar/.venv/bin/python -I -B -c "import ccie_sidecar.firewall_migration.assessment"
```

Initial behavioral RED against protocol/worker stubs used actual `-I -B -u -m` subprocesses: **26 failed, 17 passed** (the passing cases were safe rejection behavior, not completed discovery/analysis). Initial implementation passed **43 tests**; expanded goldens/context/typed-answer/privacy/file-free processing tests passed **54 tests**. A final expected-source-hash regression produced **1 failed, 57 passed** before rejecting explicit `None`/invalid expected hashes; the final worker file passed **58 tests**.

Independent review then found duplicate selected source contexts were silently merged. The new, separate `test_analysis_context_regression.py` produced genuine RED **23 failed, 4 passed** across direct assessors, bundle producer and actual isolated subprocesses. The approved shared guard then passed **27 tests**, including repeated global wrappers, source-binding non-bypass, unique other contexts and fully unscoped questions. Existing tests were not edited for that fix.

Final targeted checks:

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_analysis_worker.py
58 passed
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_analysis_context_regression.py
27 passed
```

The initial actual mixed full-feature run reported **1 failed, 876 passed**. Its sole failure was in the independently authored, actively changing `test_normalize_policies.py::test_order_and_disabled_source_declarations_survive_deferred_semantics`, outside this task; the coordinator confirmed that file was in its initial/in-flight policy TDD. No policy code/tests were changed or debugged by this worker owner. That pre-freeze run was **not full-suite GREEN** and remains recorded honestly.

After the policy author explicitly froze, the **coordinator independently ran** the stable aggregate command, with no exclusions:

```text
sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration sidecar/src/ccie_sidecar/test_fmc.py
932 passed in 7.75s
```

This coordinator-verified stable GREEN supersedes the earlier mixed WIP result. Fresh worker/shared-guard re-review was clean. Production for this slice remains frozen; no production edits followed the final checks.

Tests use synthetic source in private pipe bytes, no source tempfiles or source argv/env. They exercise partial reads/writes, EOF/truncation/oversize headers before body allocation, exact hashes, source/input phase and replay rejection, strict types/JSON, context mismatch, typed source-bound answers, related labels in B only, unrelated secret operand absence, actual full protocol-service analysis, immutable readonly output, no dummy scope and file-free processing. Current subprocess environment explicitly contains only nonsecret runtime fields. Native packaged-runtime/platform validation remains its own task.

Parser/source/node/depth/field caps and the assessment/schema cap apply in addition to frame caps. Source parsing and output generation remain in-memory and can require substantially more memory than input sizes; there is no target-scale throughput/memory guarantee. No app build, dependency install, live device/manager/LLM/DNS operation, process supervisor, actual artifact publication or target/traffic claim is made.

## Explicit semantic B-body version dispatch (v2)

`analysis_protocol` now admits **exact semantic input-body version 1 or 2**, not arbitrary/future/numeric-coerced versions. V1 `analysis_inputs` remains exactly the original four decision keys; v2 is exactly those four plus `networking` and `policies`. Root input properties, source SHA, selected context and frozen scope are unchanged. The two new buckets are null or a source-SHA-bound bucket with zero or one typed `unscoped_binding` answer, `item_id=null`, and the existing component-bound logical answer ID. No other answer variant, item-targeted answer, stale source hash, cross-component answer ID or duplicate binding is admitted.

After private source/input length/hash/EOF checks and original-byte parsing, the worker dispatches only inside the private B semantic body:

- input body `version=1` → unchanged `build_assessment` / `canonical_assessment_bytes` → four-component `source_assessment` version 1;
- input body `version=2` → explicit `build_assessment_v2` / `canonical_assessment_v2_bytes` → six-component `source_assessment` version 2.

No default silently changes to 2. Existing context-witness/duplicate-context checks and source-bound unscoped bindings still apply, including the new component bindings. All six assessors see the same selected context/frozen feature scope. The body projection and representation-versus-original-source trust boundary are detailed in [FIREWALL_MIGRATION_ASSESSMENT.md](FIREWALL_MIGRATION_ASSESSMENT.md#explicit-semantic-assessment-v2-bounded-python-integration).

**Transport/native controls remain exactly version 1:** same `FWA1` header, ten root properties, purposes, role/slot values, caps, phases, sequences, safe error codes, EOF requirement and completion hashing. There are no new controls, artifact IDs or invented approval objects. Both versions still output into the native-preallocated `source_assessment` slot; v2 is a protected semantic body, not another execution/public contract version.

Actual isolated `-I -B -u -m` subprocess tests cover v2 success, exact private body/output/completion hashes, readonly source facts, ready flushing, EOF, malformed source/input hash/phase/truncation, unknown body versions/keys/context, duplicate selected-context witnesses, empty stderr, secret operand non-disclosure, v1 canonical compatibility and unchanged v1 control envelopes. Initial worker RED was **2 failed, 9 passed**, because it still produced a v1 body; explicit body dispatch made it GREEN. Final dedicated v2 tests: **79 passed in 3.14s**. After explicit production/test freeze, the exact aggregate feature + mocked FMC command reported **1041 passed in 10.77s** (962 unchanged baseline + 79 new tests). No production/test edits followed that freeze.

The actual native artifact envelope already allows generic protected `source_assessment` and `analysis_inputs` roles with container `format_version=1`. That is **not semantic-body-v2 admission or permission to publish/finish a native job**. Native must explicitly admit the role/body-version pairing and verify its owned runtime/source/inputs/output binding before real publication/finish; this Python-only slice implements none of those native gates. No app/runtime packaging, real artifact/native-controller integration or compiler/target/traffic readiness is claimed by these source-only tests.

Coordinator-approved review subsequently thawed only the v2 representation fix and new review regression file: selected/unresolved policy field accounting must stay blocked, while unselected/out-of-domain accounting stays pending; malformed/nonentry resource targets now reject with owned `AssessmentError` rather than absent-view `KeyError`. Initial behavioral RED was **9 failed, 1 passed**; expanded v2/review/worker tests are **96 passed in 4.32s**. After explicit source/test re-freeze, the unchanged exact aggregate command reported **1058 passed in 11.73s**. This supersedes the pre-review 1041 result. No wire/schema/native admission changes or production/test edits followed that re-freeze; the native role/body-version/publication gate above remains future work.
