# Synthetic native v3 source-flow proof

## Scope and freeze

Only `src-tauri/tests/firewall_migration_flow_v3_test.rs` and this document are owned by this change. No production, Python, existing-test, Cargo, runtime, command, migration, or application changes. The fixture imports actual production modules directly, not existing test modules; it does not repeat their test cases. Unix-gated; actual runtime evidence is macOS only, not Windows/Linux certification.

The initial SOURCE freeze digest over native firewall modules, Python firewall modules and Python firewall tests (excluding `__pycache__`) was `c161919fc92d3a7b8f0d57c812d3cb2466edec55f1dba4f4b67089f77cf1954d`. Existing TEST fingerprints:

- `firewall_migration_bootstrap_flow_test.rs`: `9866e17be75b3b3deafbebf0e61aa6fbbd4220ca953ed274045235f76b5ca8c8`
- `firewall_migration_analysis_body_v3_test.rs`: `a748b0c516afb55f85c8b4ac68e84b392381002d58463a5e91d3a0fe09b90f34`

Python was subsequently explicitly thawed by the coordinator for two separate reviewer fixes in `assessment_v3.py` and new regression tests. Installed-worker execution paused on receipt of that notice and resumed only after explicit SOURCE/TESTREFROZEN authorization. Final `assessment_v3.py` SHA-256 is `97d2442c5781ecfadc2fda5991a9202b32a14c347adf209e93695f577fb5deeb`, matching the coordinator's refreeze. The final combined source/test digest using the same command is `fb8deaa03494df3c3ce63dd26607b960524543fdf206fec02dfe6fbd0f7b4c4a`; the change from the initial digest reflects the coordinated reviewer changes, not edits by this task. Both existing native TEST fingerprints above remain identical. New test TESTFREEZE SHA-256 is `dcd32045758b6433a9fa9224bfb86bc1ee829375b66fe8d1270e73c7904149b2`.

## Real composition under test

The self-contained fixture uses actual V0041/V0110/V0111/V0112 migrations in a private temporary SQLite database with foreign keys enabled, a synthetic envelope/project/snapshot, an in-memory `Arc<VaultLock>` key, actual AES-GCM artifact storage and 0700 private parents. There is no application database or keychain access.

A byte-constant source is directly published through `Service::publish` as `source_text`, recorded as the actual snapshot source, and never written in plaintext. It includes an explicit IPv4 object, NAT settings and port-forward VIP, LDAP/group relationships, an antivirus profile/profile-group, and a referencing firewall policy. All names and operands are synthetic. Inputs are separately encrypted `analysis_inputs`, semantic version 3, selected VDOM blue, all eight scope features, and exactly nine null decision buckets. Null is intentional: this proof does not manufacture NAT operator answers, target authority, effective semantics, or a completeness certificate.

Actual API path:

1. `Service::publish` / `Store::record_snapshot` establish protected source and inputs.
2. `SourceFlow::start_owned` binds native snapshot/source/input references and initial parent `{ revision_id: None, revision_no: 0 }`.
3. `SourceFlow::run_started` uses actual `Controller` with the preinstalled `sidecar/.venv/bin/python`; the controller launches `-I -B -u -m ccie_sidecar.firewall_migration.analysis_worker` with framed private stdin/stdout. No fake body/helper is used.
4. Actual installed Python parses the original source and produces canonical v3 assessment bytes.
5. Actual native `AssessmentBinding::from_inputs` / `gate_output`, bootstrap output admission, AES publication, exact decrypted readback, and `finish_output_observed` run unchanged.
6. The test independently checks the returned/persisted owned job, attempt, generation, process token, slot, output role, body digest/length, semantic version 3 versus container version 1, all 21 root keys (v2 root plus coverage/questions/requirements), all nine component names, meaningful object/NAT/identity/inspection resources, bound context/scope/source, canonical bytes, and recursively read-only authority flags.
7. A reopened isolated SQLite connection must observe the same Finished attempt and persisted cleanup observation. `leader_reaped` is asserted; the cleanup warning remains `FW_BOOTSTRAP_CLEANUP_UNCONFIRMED`, never “all descendants/tree gone”.

The filesystem scan checks every isolated file, including SQLite, for source sentinels and input/output JSON marker leakage. Exactly three protected files must have the actual encrypted-container magic and private permissions; original source, inputs and output all decrypt through `Service::read`. Only ciphertext is retained on disk during the fixture; temporary roots are removed by `TempDir` afterward.

## Negative evidence and limits

- Four separate protected-input flows reject nine buckets falsely claiming v2, a missing bucket, an extra bucket, and a mismatched source hash. Each keeps exactly one owned attempt, records Failed with `Code::Body`, has no result/output artifact or cleanup-finish record, and never retries or silently upgrades.
- Wrong input-reference SHA is checked directly through actual `AssessmentBinding::from_inputs` against actual protected-read bytes. This is deliberately labeled a direct binding test, not a spawned-worker flow. It creates no attempt/output. Production SQLite correctly prohibits changing a published input's immutable hash; no trigger was disabled to fabricate a flow case.
- No fake helper, GUI/navigation, protected IPC access, app build, network/device access, package installation, or aggregate suite execution occurs here. Existing v1/v2 cases remain unchanged. Main owns adding the aggregate target and rerunning the complete aggregate after review fixes.
- Native validation remains a strict root/binding/version/read-only gate, **not** full nested schema/reprojection validation. Full nested schema, provenance/projector semantics, original-source reprojection, canonical output, and the installed interpreter/package remain in the trusted Python TCB. This integration proof does not shrink that TCB or confer execution/target authority.

## Verification record

Dedicated cached-lockfile offline harness: `/tmp/terminai-flow-v3.H263HR/Cargo.toml`; owned target directory: `/tmp/terminai-flow-v3.H263HR/target`; compact output: `/tmp/terminai-flow-v3.H263HR/proof.txt`.

Command inside an independent 120-second host supervisor:

```sh
CARGO_TARGET_DIR=/tmp/terminai-flow-v3.H263HR/target cargo test --manifest-path /tmp/terminai-flow-v3.H263HR/Cargo.toml --offline --locked --test flow_v3 -- --nocapture
```

The supervisor starts only its owned cargo process group and on timeout signals that group, waits five seconds and escalates only that owned group. Actual controller startup/overall limits are 10/30 seconds and own their worker cleanup; host supervision does not certify escaped descendants. No timeout occurred. No shared target directory is used.

After explicit refreeze, the final frozen fixture passed **3/3 native tests**, with four negative flow subcases; test execution took 11.17 seconds (compilation 2.63 seconds). The independent 120-second host guard did not fire. Real canonical output was 110634 bytes, SHA-256 `dd8d2e629008955c7c33c6c87e1a66e8555fd72dd5d5da3a7ed34b0f61cb3cab`, unchanged from the earlier provisional run. This final run includes ciphertext magic/private-permission checks and exact source/snapshot/envelope/output-slot metadata assertions.

This is new integration coverage for already-implemented behavior, not a claimed behavioral RED/implementation cycle. The first run exposed two test-fixture mistakes: an IPv4 fixture missing explicit `set type ipmask` could not promise an IPv4 resource, and an attempted metadata mutation correctly failed `FW_STATE_IMMUTABLE`. Only the new fixture was corrected. Neither is reported as a production failure or fabricated RED.

Final post-refreeze counts: **3 passed, 0 failed, 0 ignored**, four bad-input flow subcases; no imported/repeated old test cases. `rustfmt --edition 2021 --check src-tauri/tests/firewall_migration_flow_v3_test.rs` passed. SOURCE/TESTFREEZE fingerprints matched the coordinator refreeze and the unchanged old native tests. The owned 290 MB target directory was removed after verification; only the small dedicated Cargo manifest, cached lockfile and proof output remain. Main still owns aggregate target registration and the complete aggregate run; no aggregate or full Python count is claimed here.
