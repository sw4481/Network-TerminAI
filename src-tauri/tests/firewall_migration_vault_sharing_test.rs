//! Actual vault modules, without mounting commands/mod.rs or compiling the app.
#![allow(dead_code, unused_imports)]

#[path = "../src/vault/mod.rs"]
mod vault;
#[path = "../src/commands/vault_state.rs"]
mod vault_state;

use std::sync::Arc;
use std::time::Duration;
use vault::{InMemoryKeyringStore, KeyringStore, VaultLock};
use vault_state::VaultState;
use zeroize::Zeroizing;

// The source consumer requires owned shared access, not a second lock or key copy.
fn source_consumer(lock: Arc<VaultLock>) -> Arc<VaultLock> {
    lock
}

#[test]
fn source_and_native_views_share_cached_key_and_manual_lock() {
    let state = VaultState::new(
        Arc::new(InMemoryKeyringStore::new()),
        Duration::from_secs(60),
    );
    let source = source_consumer(Arc::clone(&state.lock));
    let native = Arc::clone(&state.lock);
    assert!(Arc::ptr_eq(&source, &native));
    assert!(Arc::ptr_eq(&source, &state.lock));
    assert_eq!(source.idle_timeout(), Duration::from_secs(60));
    assert!(!source.is_unlocked("synthetic"));

    state
        .lock
        .unlock("synthetic", Zeroizing::new([7; 32]), "session".into());
    assert_eq!(
        source.with_key("synthetic", |key| **key == [7; 32]),
        Some(true)
    );
    assert_eq!(native.unlocked_ids(), vec!["synthetic"]);
    assert_eq!(source.lock("synthetic").as_deref(), Some("session"));
    assert!(!native.is_unlocked("synthetic"));
    assert_eq!(state.lock.with_key("synthetic", |_| ()), None);
}

#[test]
fn expiry_and_sweep_are_shared_without_waiting_for_a_wall_clock_timeout() {
    let state = VaultState::new(Arc::new(InMemoryKeyringStore::new()), Duration::ZERO);
    let source = source_consumer(Arc::clone(&state.lock));
    state
        .lock
        .unlock("synthetic", Zeroizing::new([9; 32]), "expired".into());
    // Monotonic progress, no sleep or private clock mutation.
    let start = std::time::Instant::now();
    while start.elapsed().is_zero() {
        std::hint::spin_loop();
    }
    assert_eq!(source.with_key("synthetic", |_| ()), None);
    assert!(!state.lock.is_unlocked("synthetic"));
    assert_eq!(
        source.sweep_idle(),
        vec![("synthetic".into(), "expired".into())]
    );
    assert_eq!(state.lock.lock("synthetic"), None);
}

#[test]
fn separate_constructors_do_not_share_unlock_maps() {
    let keyring = Arc::new(InMemoryKeyringStore::new());
    let first = VaultState::new(keyring.clone(), Duration::from_secs(60));
    let second = VaultState::new(keyring, Duration::from_secs(60));
    assert!(!Arc::ptr_eq(&first.lock, &second.lock));
    first
        .lock
        .unlock("synthetic", Zeroizing::new([3; 32]), "first".into());
    assert!(!second.lock.is_unlocked("synthetic"));
    second.lock.lock("synthetic");
    assert!(first.lock.is_unlocked("synthetic"));
}

#[test]
fn store_keeps_the_supplied_in_memory_keyring() {
    let keyring = Arc::new(InMemoryKeyringStore::new());
    let state = VaultState::new(keyring.clone(), Duration::from_secs(60));
    state
        .store
        .store_auto_unlock_passphrase("synthetic", &Zeroizing::new(b"fixture-passphrase".to_vec()))
        .unwrap();
    let account = "ccie-terminal.vault.synthetic.auto-passphrase";
    assert_eq!(keyring.get(account).unwrap(), b"fixture-passphrase");
    state
        .store
        .remove_auto_unlock_passphrase("synthetic")
        .unwrap();
    assert!(keyring.get(account).is_err());
}
