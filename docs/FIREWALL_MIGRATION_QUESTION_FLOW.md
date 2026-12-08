# Question candidate protected-flow verification

## Scope

Verification-only T03/T11 composition, not production glue. Adds exactly one standalone Rust happy-path case plus a static non-collected Python helper. The test directly wires production modules, following the existing `firewall_migration_flow_v3_test.rs` pattern; it does **not** import/include that old test module. Existing producer (`fd431`), encoder (`65f6`), requirements/UI (`c122` + `54682`), schemas, protocols, commands and old tests remain frozen.

Repository additions only:

- `src-tauri/tests/firewall_migration_question_candidate_flow_test.rs`
- `sidecar/tests/firewall_migration/question_flow_fixture.py`
- this document

No network calls, target calls, installs, commits, application database, real vault/profile/keychain/manager/App access, root Cargo build or shared-target cleanup. SQLite is a new private temporary fixture; its vault is an in-memory synthetic key.

## What the one case exercises

1. A trusted static helper reuses `test_question_candidate.py`'s actual fixture builder and synthetic source, adding a static fake FSSO declaration for runtime-evidence coverage. Source and baseline v3 inputs return only over framed private stdio; no plaintext source/result files or data arguments/environment.
2. Actual `Service.publish` encrypts the source and first inputs, and the actual store records the source snapshot. Actual `SourceFlow.start_owned` / `run_started`, with the installed isolated Python worker and real Controller, finishes the baseline Analyze.
3. Actual Service decrypts the protected baseline body, original source and first inputs. Rust selects an offered directory-product question and constructs a synthetic bound `active_directory` proposal from those actual bytes. The trusted private driver receives those readbacks and proposal over the bounded channel, calls real `question_candidate.encode_candidate`, and returns **only canonical candidate bytes**, never a private class representation.
4. Service publishes those bytes as a new input ID owned by the **same snapshot**. A second fresh Analyze binds that new ID and finishes through the actual worker. Its protected output is decrypted.
5. Assertions cover the same original SHA, selected question answered, unchanged old input bytes and baseline bytes, unchanged source/input/baseline artifact metadata, unchanged source metadata/context/scope, canonical candidate readback, and five encrypted blobs: source/input1/model1/input2/model2. The isolated SQLite/files are scanned for fake plaintext canaries and private body/input keys.
6. Assessment/read-only flags stay true; effective/absolute resolution, source coverage, execution, target binding and protection/equivalence flags stay false. All requirements stay unresolved, explicitly including exact AD identifiers, supported user-IP architecture and identity-enforcement evidence. Both cleanup observations report leader reaped and `FW_BOOTSTRAP_CLEANUP_UNCONFIRMED`—not whole-process-tree absence.

The private helper uses a Unix socket pair connected to stdio, a four-byte length frame, 1 MiB input/output caps, cleared environment and isolated `-I -B` Python. Only the trusted helper path and a fixed mode enter argv. One host absolute 15-second exchange deadline covers write/read/EOF/exit polling; a 12-second helper alarm also covers imports. Helper stderr is discarded and helper exceptions never print operands, representations or tracebacks. An owned Child guard terminates/reaps that helper on failure and disarms immediately after a successful reap, without PID discovery or broad kills. Worker startup/overall budgets remain 10/30 seconds per Analyze. These are ordinary host/runtime deadlines, not universal guarantees for uninterruptible kernel operations.

## Observed verification

Owned offline leaf harness: `/tmp/terminai-question-flow-b1zhptks`.

Its small manifest/lock were copied from **read-only** `/tmp/terminai-firewall-native-main.YKoL0X`. The only manifest addition is the standalone `question_flow` target; `flow_v3` remains present with all **3** cases. All **140** external name/version/source/checksum tuples match the root lock. No dependency changes/downloads.

Actual final invocation:

```sh
python3 -I /tmp/terminai-question-flow-b1zhptks/verify.py
```

The retained supervisor uses a cleared environment except PATH/HOME/TMPDIR and sets `CARGO_TARGET_DIR=/tmp/terminai-question-flow-b1zhptks/target`, `CARGO_NET_OFFLINE=true`, dev/test debug info to `0`, `CARGO_INCREMENTAL=0`, and `CARGO_BUILD_JOBS=2`. Its exact Cargo commands are:

```sh
cargo test --manifest-path /tmp/terminai-question-flow-b1zhptks/Cargo.toml --offline --locked --no-fail-fast -- --test-threads=2
cargo test --manifest-path /tmp/terminai-question-flow-b1zhptks/Cargo.toml --offline --locked --test question_flow -- --nocapture
cargo test --manifest-path /tmp/terminai-question-flow-b1zhptks/Cargo.toml --offline --locked -- --list
rustfmt --edition 2021 --config skip_children=true --check '/Users/shaunwhi/CCIE Terminal/src-tauri/tests/firewall_migration_question_candidate_flow_test.rs'
```

Final full harness: **188 passed, 0 failed** = inherited **187** + **1** new case. The proof command repeats the new case once (not a second distinct case). Listing found **188 distinct full names and 188 distinct leaf names**, with no name duplicates. `flow_launch` intentionally inherits 15 bootstrap-flow cases; `runtime_repair` inherits 12 runtime cases. Those are already in the inherited 187, not additional independent coverage. No Python test suite/count is claimed; the helper has no `test_` prefix and adds no collected test. Helper AST syntax check and scoped Rust formatting check passed.

| Leaf target | Passed |
|---|---:|
| library (existing service tests) | 11 |
| access | 6 |
| analysis_body | 10 |
| analysis_body_v3 | 4 |
| analysis_protocol | 16 |
| bootstrap | 11 |
| canonical_bytes | 1 |
| cleanup_observation | 8 |
| codec | 4 |
| controller | 17 |
| controller_exit_regression | 3 |
| files | 9 |
| flow_launch (includes 15 inherited flow tests) | 22 |
| flow_v3 (unchanged) | 3 |
| foreign_ids | 3 |
| identifiers | 2 |
| intake | 15 |
| key_guard | 8 |
| metadata | 9 |
| question_flow (new) | 1 |
| runtime_lease | 7 |
| runtime_repair (includes 12 inherited runtime tests) | 14 |
| vault_sharing | 4 |
| doctests | 0 |

The first two verification attempts compiled and executed both native analyses but failed a new assertion that mistakenly used **issue codes** as destination-requirement codes. The initial source also lacked an FSSO declaration. Only the new helper/test were corrected. These are verification-fixture/assertion failures, **not behavioral RED evidence** for existing production functionality; no production fix or native API workaround was made. Their small logs remain retained.

Final corrected absolute-path run took 61.31 seconds; sampled target high-water was **264,487,244 bytes**, below 1 GiB; sampled minimum free space was **10,895,757,312 bytes**, above 8 GiB. Supervisor checks these ceilings every 200 ms with a 480-second whole-invocation deadline; the shell call also had a 540-second host timeout. Sampling is an observed/enforced polling limit, not a hard filesystem quota or proof against transient between-sample overshoot. Each pass/fail invocation removed **only its own new target**, and final absence was explicitly verified. No `cargo clean`, shared target/cache/dist/node_modules/.venv deletion occurred. Small manifest, lock, supervisor, commands, logs, freeze inventory and result JSON remain in that private directory.

A 124-file SHA-256 freeze inventory spanning existing native/Python implementation/tests and the existing requirements/UI tree matched before and after final verification. Root lock and leaf lock stayed unchanged.

| Evidence | SHA-256 |
|---|---|
| new Rust test | `96383706a909ee52cfa5e45d7461be22a1edbb4ef46b7465c11f188cba775770` |
| static Python helper | `1b47918286b0038778704f5a715eca3ab5c22a20d4ec2ca43733c56546822f7c` |
| root `src-tauri/Cargo.lock` | `7807628892c3b7750fe6d636ab5f69534714fe4c04a6796012e2bda81cce60c4` |
| inherited leaf lock | `66fbaf3a01cfd262091c470275b87cde52902b6179bf0c0a8895fd3c6dc60f61` |
| synthetic owned source | `2b5956f31ea6fad5f0310298e1b582c783be94f5b25e424fff7b8d2a3e96e212` |
| canonical candidate inputs | `82d6482f86749b25225ed1c224762f06d5f632a34f91853b5161f0e153da457f` |
| native reassessed body | `e276ce66c2850d800f7ad8c8378920387053e8b7d5cf891d1af48e55bf35edd4` |

Retained evidence: `freeze.json`, `final-result.json`, `final-commands.json`, `final-full.log`, `final-proof.log`, `final-list.log`, earlier failed-run logs, and the small leaf manifest/lock under the owned harness directory above.

## Source-locator portability follow-up

Static review found that walking three parents directly from `file!()` assumes an absolute compiler source path. The **new test only** now resolves `PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(file!()).canonicalize()` before walking parents. An absolute source path overrides the manifest base; a relative test path resolves against its leaf manifest and follows trusted source symlinks to the real repository. The pre-existing locator in the old `flow_v3` test remains untouched and is a separate follow-up. This is a verification-harness path correction, not source-behavior RED evidence.

An additional private leaf lives at `/tmp/terminai-question-relative-6nv__5f_`, with exactly one `question_flow` target whose manifest path is `tests/firewall_migration_question_candidate_flow_test.rs`, plus trusted `tests`/`src`/`migrations` symlinks. Other inherited targets remain absolute and unchanged; there is no old-test import or replacement. Both leaf manifests retain exactly one `flow_v3` and one `question_flow` target. Their separate runs exercise the same one new case, not independent extra coverage. The test emits `QUESTION_FLOW_LOCATOR` from the actual compiled `file!()` so compiler normalization cannot be mistaken for relative-path proof.

Both corrected runs passed their full **188-case** aggregate, the separate one-case proof repeat, and the 188-case listing. Actual compiler-source observations from `final-proof.log`:

```text
absolute leaf: QUESTION_FLOW_LOCATOR file=/Users/shaunwhi/CCIE Terminal/src-tauri/tests/firewall_migration_question_candidate_flow_test.rs absolute=true
relative leaf: QUESTION_FLOW_LOCATOR file=tests/firewall_migration_question_candidate_flow_test.rs absolute=false
```

Thus the owned relative target genuinely exercised a relative `file!()` path; Cargo did **not** normalize it to absolute. This is not a root-crate/full-App build claim. The same synthetic source/candidate/body hashes and five-blob proof were reproduced in both modes.

The relative harness explicitly sets `autotests = false` and `autobins = false` in **its own temporary manifest**, retaining all 23 explicitly configured library/test targets. Initial relative harness setup failed compilation because trusted directory symlinks exposed unrelated automatically discovered repository tests, then `src/main.rs`. These were leaf-harness configuration failures, not production-behavior RED; no unrelated test or application binary executed. Both failed invocations removed their own target; their small logs/results are retained with `autodiscovery-failure-` and `binary-autodiscovery-failure-` prefixes. No repository manifest/source was changed to make the leaf compile.

Actual relative invocation:

```sh
python3 -I /tmp/terminai-question-relative-6nv__5f_/verify.py
```

This runs the same three Cargo commands/environment/resource guard listed above, substituting `/tmp/terminai-question-relative-6nv__5f_` for the absolute-leaf directory. Results after the locator correction:

| Mode | Full cases | Separate proof repeat | Elapsed | Sampled peak target | Sampled minimum free | Owned target absent |
|---|---:|---:|---:|---:|---:|---|
| absolute | 188 passed | 1 passed | 61.31 s | 264,487,244 bytes | 10,895,757,312 bytes | verified |
| relative | 188 passed | 1 passed | 53.32 s | 264,486,959 bytes | 10,868,731,904 bytes | verified |

These are **188 distinct cases total**, not 376 independent cases. Both listings have 188 distinct full names and leaf names; unchanged `flow_v3` still contributes exactly three. The corrected new Rust file and unchanged helper were separately SHA-frozen in `portability-freeze.json` in both leaf directories before these runs and rechecked afterwards, in addition to the unchanged 124-file pre-existing freeze and 140 external lock tuples. Scoped rustfmt passed again. Both owned target paths were explicitly checked absent after all invocations.

## Independent coordinator verification

After the locator correction, the coordinator verified the Rust and helper freeze
hashes, confirmed all three owned target directories absent and found no matching
verification processes. A separate main-owned supervisor then ran:

```sh
python3 -I /tmp/terminai-firewall-native-main.YKoL0X/verify_question_roundtrip.py
```

Its offline/locked, debug-info-free, two-job leaf suite passed **188 cases**, with
exit 0 and no failed summaries, in **61.89 seconds**. Its sampled peak target was
**255,159,289 bytes**; minimum observed free space was **10,671,104,000 bytes**.
The monitor enforced a 1 GiB owned-target / 8 GiB free-space polling budget and
240-second host deadline; this is not a hard filesystem quota or kernel guarantee.
The supervisor removed only its own target in `finally`, asserted absence, and
the coordinator separately checked all owned targets absent afterward. Small
manifest/lock/script/log/proof files remain; no shared cache or build was deleted.

Main evidence: `question-main-1796320011246100000.json` and the corresponding
`.log` under `/tmp/terminai-firewall-native-main.YKoL0X/`. The main manifest adds
`question_flow` without removing `flow_v3` or duplicating the inherited runtime
wrapper. Independent static Rust recheck resolved the new locator finding and
found no additional path/helper-ownership issue. The owned relative-mode proof
above remains author-run evidence, not an independent root-crate/App run.

## Deliberate limits

This proves one synthetic private composition, not native IPC admission, secure UI clearance, live target suitability, AD/runtime verification, source coverage completeness, execution authority, or production integration wiring. It does not import an old test module to inflate counts, forge SQL state to admit an analysis, or claim child cleanup as whole-tree proof. The full application build, Python suite, GUI and credentialed devices were not exercised. Independent coordinator leaf verification is recorded above; root-crate/App verification remains separate.
