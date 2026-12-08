use std::sync::Arc;

/// Vault-related state bundle: keyring-backed CRUD store + idle-lock map.
pub struct VaultState {
    pub store: crate::vault::VaultStore,
    pub lock: Arc<crate::vault::VaultLock>,
}

impl VaultState {
    pub fn new(keyring: Arc<dyn crate::vault::KeyringStore>, idle: std::time::Duration) -> Self {
        Self {
            store: crate::vault::VaultStore::new(keyring),
            lock: Arc::new(crate::vault::VaultLock::new(idle)),
        }
    }
}
