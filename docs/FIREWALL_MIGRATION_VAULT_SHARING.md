# Firewall migration vault sharing seam

## Frozen API and integration boundary

`src-tauri/src/commands/vault_state.rs` extracts the existing `VaultState` bundle and constructor from `commands/mod.rs:485–498`. The only ownership change is:

```rust
pub lock: Arc<crate::vault::VaultLock>
// constructor
lock: Arc::new(crate::vault::VaultLock::new(idle))
```

The leaf imports `std::sync::Arc` itself. `store: VaultStore` and `new(Arc<dyn KeyringStore>, Duration) -> Self` retain their existing behavior. There is no shared-lock method, key-copy API, new factory, unsafe implementation, or crypto change.

The leaf is NOT app-mounted. After review, the central integration owner must replace the old definition with a private `mod vault_state;` and `pub use vault_state::VaultState;`, preserving the public `commands::VaultState` path. This task did not change `commands/mod.rs`, AppState, runtime, Cargo files, or existing tests.

NativeContext's integration attestation must be: one live `VaultState` supplies all consumers through `Arc::clone(&state.vault.lock)`. SourceFlow must receive that Arc, never a newly constructed empty lock or copied cached key. The shared allocation contains the same cached keys, idle timeout, activity timestamps, and lock map. Derived key inspection remains inside `with_key`; tests return only a comparison boolean, not key bytes. Separate `VaultState::new` calls intentionally create separate locks and must not substitute for sharing the live state.

## Test-first proof

New test: `src-tauri/tests/firewall_migration_vault_sharing_test.rs`. It includes the actual production vault module tree and the new leaf via `#[path]`; there are no snippet-only substitutes, fake VaultStore/Lock implementations, DB adapters, database connections, or OS-keyring operations. The in-memory keyring fixture follows existing `vault_envelope_test.rs` usage.

The leaf initially contained the exact old definition/constructor (plus its standalone Arc import). The first attempt also found a test-fixture argument mismatch: `store_auto_unlock_passphrase` requires `&Zeroizing<Vec<u8>>`, not bytes. That fixture was corrected before accepting RED.

Accepted RED: five E0308 ownership errors, including `expected &Arc<VaultLock>, found &VaultLock` at the source consumer's `Arc::clone(&state.lock)`. This is a compile-time integration limitation of the old field type, NOT a demonstrated preexisting runtime bug and NOT a missing-new-method test.

GREEN after the two Arc changes: **4 passed, 0 failed**:

- Source/native Arc views and state field are pointer-identical; synthetic unlock/cache visibility and manual locking propagate across views.
- Zero-idle expiry is rejected across views and a sweep removes the same entry. Monotonic-clock progress is checked without sleeping or mutating private state.
- Separate constructors do not share unlock maps, even with the same keyring.
- VaultStore still writes/deletes through the supplied `InMemoryKeyringStore`.

The source consumer in this small proof is an `Arc<VaultLock>`-typed ownership boundary, not an instantiated SourceFlow or NativeContext. Full application compilation and runtime wiring were deliberately NOT performed; integration owner must verify those after mounting the re-export.

## Commands and dependency isolation

Owned disposable harness: `/tmp/terminai-vault-sharing.LDqzi3`. Its Cargo library path pointed directly at the new test. It declared only cached vault dependencies (`aes-gcm`, `rand_core`, `zeroize`, `thiserror`, `uuid`, `rusqlite`, `parking_lot`, `serde`, `serde_json`, `argon2`, `base64`, `keyring`, `log`, `csv`), using the same versions as the repository. No installs or network access.

An initial offline generated lock was superseded before the accepted frozen proof by a COPY of `src-tauri/Cargo.lock`. An offline resolution pruned that copied lock for the harness package; a read-only comparison confirmed every resulting dependency name/version was present in the repository lock. The original repository lock was never changed.

```sh
cp '/Users/shaunwhi/CCIE Terminal/src-tauri/Cargo.lock' /tmp/terminai-vault-sharing.LDqzi3/Cargo.lock
cargo test --manifest-path /tmp/terminai-vault-sharing.LDqzi3/Cargo.toml --offline --lib
# Restore exact old field/constructor in the owned leaf for accepted RED, then run:
cargo test --manifest-path /tmp/terminai-vault-sharing.LDqzi3/Cargo.toml --offline --locked --lib
# exit 101: five E0308 ownership mismatches only.
# Restore Arc field/constructor for frozen GREEN, then run the identical command:
cargo test --manifest-path /tmp/terminai-vault-sharing.LDqzi3/Cargo.toml --offline --locked --lib
# 4 passed; 0 failed.
rustfmt --edition 2021 --check --config skip_children=true '/Users/shaunwhi/CCIE Terminal/src-tauri/src/commands/vault_state.rs' '/Users/shaunwhi/CCIE Terminal/src-tauri/tests/firewall_migration_vault_sharing_test.rs'
# success; no root formatting or child-module edits.
```

Cleanup: the owned disposable harness, copied/pruned lockfile, and target directory were removed after verification. No shared harness or other owner's files were removed. The only retained task outputs are the new leaf, new test, and this document; no commit was made.
