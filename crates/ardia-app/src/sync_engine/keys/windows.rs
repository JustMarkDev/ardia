use crate::platform::sync_key_adoption::SecureKeyStore;
use crate::sync_engine::keys::{KeyStore, plain_account};
use parking_lot::Mutex;
use std::path::Path;
use zeroize::Zeroizing;

static SEALED_KEY_FILES: Mutex<()> = Mutex::new(());

pub struct SealedKeyStore {
    folder: crate::os_secrets::sealed_folder::SealedFolder,
}

impl SealedKeyStore {
    pub fn new(
        data_dir: &Path,
        test_instance: bool,
        sealer: Box<dyn crate::os_secrets::sealed_folder::Sealer>,
    ) -> Self {
        SealedKeyStore {
            folder: crate::os_secrets::sealed_folder::SealedFolder::new(
                data_dir,
                crate::os_secrets::sealed_folder::SYNC_KEYS,
                test_instance,
                sealer,
            ),
        }
    }
}

impl KeyStore for SealedKeyStore {
    fn load(&self, account: &str) -> Option<Zeroizing<Vec<u8>>> {
        self.lookup(account)
            .inspect_err(|problem| log::warn!("[sync] the sync key couldn't be read: {problem}"))
            .ok()
            .flatten()
    }

    fn save(&self, secret: &[u8], account: &str) -> bool {
        if !plain_account(account) {
            return false;
        }
        let _serialized = SEALED_KEY_FILES.lock();
        self.folder
            .save(account, secret)
            .inspect_err(|problem| log::warn!("[sync] the sync key couldn't be saved: {problem}"))
            .is_ok()
    }

    fn delete(&self, account: &str) {
        if !plain_account(account) {
            return;
        }
        let _serialized = SEALED_KEY_FILES.lock();
        for removed in [
            self.folder.delete(account),
            self.folder.delete_earlier(account),
        ] {
            if let Err(problem) = removed {
                log::warn!("[sync] the sync key couldn't be removed: {problem}");
            }
        }
    }
}

impl SecureKeyStore for SealedKeyStore {
    fn lookup(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        if !plain_account(account) {
            return Err("invalid sync key account".into());
        }
        let _serialized = SEALED_KEY_FILES.lock();
        if let Some(found) = self.folder.load(account)? {
            return Ok(Some(found));
        }
        let Some(earlier) = self.folder.load_earlier(account)? else {
            return Ok(None);
        };
        let adopted = self.folder.save(account, &earlier).is_ok()
            && self
                .folder
                .load(account)
                .ok()
                .flatten()
                .is_some_and(|stored| stored.as_slice() == earlier.as_slice());
        if !adopted {
            log::warn!("[sync] the sync key couldn't move to its new file name yet");
        }
        Ok(Some(earlier))
    }
}

#[cfg(windows)]
pub fn store_for(data_dir: &Path, scratch: bool) -> Box<dyn KeyStore> {
    use crate::platform::sync_key_adoption::AdoptingKeyStore;
    use crate::sync_engine::keys::uses_keychain;

    Box::new(AdoptingKeyStore::new(
        Box::new(SealedKeyStore::new(
            data_dir,
            !uses_keychain(data_dir, scratch),
            Box::new(crate::os_secrets::dpapi::Dpapi),
        )),
        data_dir,
    ))
}
