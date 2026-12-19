use crate::sync_engine::keys::adopting::{AdoptingKeyStore, SecureKeyStore};
use crate::sync_engine::keys::{
    FileKeyStore, KeyStore, hex_decode, hex_encode, plain_account, uses_keychain,
};
use std::path::Path;
use zeroize::Zeroizing;

pub struct SecretServiceKeyStore;

impl KeyStore for SecretServiceKeyStore {
    fn load(&self, account: &str) -> Option<Zeroizing<Vec<u8>>> {
        self.lookup(account)
            .inspect_err(|problem| log::warn!("[sync] the sync key couldn't be read: {problem}"))
            .ok()
            .flatten()
    }

    fn save(&self, secret: &[u8], account: &str) -> bool {
        use crate::os_secrets::secret_service::{SYNC_KEY, store};
        if !plain_account(account) {
            return false;
        }
        store(&SYNC_KEY, account, hex_encode(secret).as_bytes())
            .inspect_err(|failure| log::warn!("[sync] the sync key couldn't be saved: {failure}"))
            .is_ok()
    }

    fn delete(&self, account: &str) {
        use crate::os_secrets::secret_service::{SYNC_KEY, clear};
        if plain_account(account)
            && let Err(failure) = clear(&SYNC_KEY, account)
        {
            log::warn!("[sync] the sync key couldn't be removed: {failure}");
        }
    }
}

impl SecureKeyStore for SecretServiceKeyStore {
    fn lookup(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        use crate::os_secrets::secret_service::{SYNC_KEY, lookup};
        if !plain_account(account) {
            return Err("invalid sync key account".into());
        }
        lookup(&SYNC_KEY, account)
            .map_err(|problem| problem.to_string())?
            .map(|stored| {
                hex_decode(&stored).ok_or_else(|| "invalid key in the system keyring".into())
            })
            .transpose()
    }
}

pub fn store_for(data_dir: &Path, scratch: bool) -> Box<dyn KeyStore> {
    if uses_keychain(data_dir, scratch) {
        return Box::new(AdoptingKeyStore::new(
            Box::new(SecretServiceKeyStore),
            data_dir,
        ));
    }
    Box::new(FileKeyStore::new(data_dir))
}
