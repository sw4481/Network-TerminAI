# Firewall Migration Cleanup Observation

## Bounded T03 metadata seam

This unwired native metadata extension separates source-analysis result acceptance from process cleanup observations. It does not launch or signal processes, validate bodies, run migrations automatically, or approve deletion/mutation. Controller integration remains separately owned; no controller type is imported.

### APIs

- `GroupSignal::{Delivered, Absent, PermissionUnconfirmed}` is a closed native-reported signal-call outcome, not a process-tree verdict.
- `CleanupObservation { leader_reaped: bool, group_signal: GroupSignal }` contains only native caller facts. `warning()` always returns `FW_BOOTSTRAP_CLEANUP_UNCONFIRMED`: **no enum outcome proves all descendants are gone**. `PermissionUnconfirmed` additionally records that signal delivery itself was permission-unconfirmed; inspect the retained enum rather than interpreting the common warning as delivery success.
- `Store::finish_output_observed(expected, artifact_id, sha256, completed_sequence, observation)` requires `leader_reaped == true`, applies the exact existing finish validation/CAS through a private borrowed-Connection helper, then inserts the immutable observation in the **same transaction**. Any validation/CAS/insert/commit failure prevents both accepted result and new observation. Actual native cleanup failure/unreaped leader must not be converted into an observed finish.
- `Store::cleanup_observation(project_id, job_id, attempt)` returns `Option<CleanupObservation>` for that exact attempt, not the latest retry. `None` means **UNKNOWN**, never verified cleanup. The read requires V0112; absent-schema errors are not silently treated as an observation.
- Existing `finish_output` retains its signature, behavior, validation order and old-schema support. It never accesses the new table. Legacy `Finished` with missing observation does not establish cleanup proof.

The native caller must supply actual owned-controller facts and perform Service/readback, exact role-body admission and valid completion/exit checks outside database locks. IDs, schemas, echoed tokens and persisted facts are not issuer/OS authority. A macOS sole-zombie process group can yield SIGKILL EPERM despite a valid leader exit. A valid **read-only** result may finish after leader reaping with `PermissionUnconfirmed` plus its retained warning; it must not be displayed as verified descendant cleanup. This library does not independently establish that OS behavior.

### V0112 retention

`fw_migration_bootstrap_cleanup` has exactly `(project_id, job_id, attempt, leader_reaped, group_signal)`. The composite primary key and FK reference the exact V0111 attempt with RESTRICT. Boolean/finite-enum constraints and unconditional update/delete/duplicate-insert triggers retain immutable facts, including against `INSERT OR REPLACE` with recursive triggers off. No PID, path, stderr, source, arbitrary JSON, tree-gone boolean or caller-authored diagnostic is stored. V0110/V0111 are unchanged.

Missing observations and **all** retained observations leave descendant cleanup uncertain. Any future deletion, key retirement or mutation orchestrator must inspect that uncertainty; no observation or warning grants permission. Existing retained-attempt/output counts still block erasure even when active count is zero. Reopen only reads retained facts; there is no autorun, replay, GC or retirement implementation.

### Verification and limits

The new Unix synthetic fixture uses actual V0041/V0110/V0111/V0112 migrations, isolated temporary SQLite, an isolated in-memory VaultLock and actual artifact Service publication/readback of synthetic bytes. It does not fabricate process or body-schema validation, use the user's application DB/vault/keychain, or exercise a real controller/device.

Behavioral RED used compiling wrappers that delegated observed finish to legacy finish and returned no observation. After correcting fixture root permissions, the assertion failed specifically with `None` versus `Some(CleanupObservation { leader_reaped: true, group_signal: PermissionUnconfirmed })`; the result had finished but uncertainty was lost. Missing methods/compilation and the earlier fixture setup failure are not counted as behavioral RED.

Final bounded author GREEN: **8 new tests plus 11 unchanged bootstrap tests**, covering analyze result with retained warning, every signal's non-proof semantics, legacy old-schema finish and missing observation, unreaped rejection, stale/cancel/retry/pending-delete rejection, transaction rollback on observation insertion failure, exact FK/closed columns/enum/boolean, duplicate/REPLACE/update/delete retention, and file-DB reopen/exact-attempt reads/deletion refs/no autorun. Main owns the independent prior-74 aggregate and reviews; no aggregate success is claimed here.

Author commands used owned `/tmp/t03-cleanup-observation.nNrAzq` with its own target directory and the already-cached locked native-harness dependency set:

```sh
CARGO_TARGET_DIR=/tmp/t03-cleanup-observation.nNrAzq/target cargo test --manifest-path /tmp/t03-cleanup-observation.nNrAzq/Cargo.toml --offline --locked
CARGO_TARGET_DIR=/tmp/t03-cleanup-observation.nNrAzq/target cargo clippy --manifest-path /tmp/t03-cleanup-observation.nNrAzq/Cargo.toml --offline --locked --all-targets -- -D warnings -A clippy::type_complexity
rustfmt --edition 2021 --check 'src-tauri/src/firewall_migration/bootstrap.rs' 'src-tauri/tests/firewall_migration_cleanup_observation_test.rs'
```

The type-complexity allowance matches existing project Cargo policy for the pre-existing metadata tuple. An initial strict harness Clippy run without that allowance failed only on that existing tuple. No root Cargo command, shared target, whole-crate formatter, app build, installs, network, real process supervision, existing-test modification, commits or pushes were used. Owned build output is removed after checks, retaining only small command/result evidence. Windows and full application integration are unverified.
