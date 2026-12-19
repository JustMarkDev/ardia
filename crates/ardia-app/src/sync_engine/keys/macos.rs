use crate::sync_engine::keys::{FileKeyStore, KEYCHAIN_SERVICE, KeyStore, uses_keychain};
use std::path::Path;
use zeroize::Zeroizing;

pub struct KeychainKeyStore {
    service: String,
}

impl KeychainKeyStore {
    pub fn new(service: &str) -> Self {
        KeychainKeyStore {
            service: service.to_owned(),
        }
    }
}

impl KeyStore for KeychainKeyStore {
    fn load(&self, account: &str) -> Option<Zeroizing<Vec<u8>>> {
        use security_framework::passwords::{PasswordOptions, generic_password};
        let options = PasswordOptions::new_generic_password(&self.service, account);
        generic_password(options).ok().map(Zeroizing::new)
    }

    fn save(&self, secret: &[u8], account: &str) -> bool {
        use security_framework::access_control::{ProtectionMode, SecAccessControl};
        use security_framework::passwords::{PasswordOptions, set_generic_password_options};
        let options = |protected: bool| {
            let mut options = PasswordOptions::new_generic_password(&self.service, account);
            options.set_label(&self.service);
            options.set_access_synchronized(Some(false));
            if protected
                && let Ok(control) = SecAccessControl::create_with_protection(
                    Some(ProtectionMode::AccessibleAfterFirstUnlockThisDeviceOnly),
                    0,
                )
            {
                options.set_access_control(control);
            }
            options
        };
        set_generic_password_options(secret, options(true)).is_ok()
            || set_generic_password_options(secret, options(false)).is_ok()
    }

    fn delete(&self, account: &str) {
        use security_framework::passwords::{PasswordOptions, delete_generic_password_options};
        let options = PasswordOptions::new_generic_password(&self.service, account);
        let _ = delete_generic_password_options(options);
    }
}

pub fn store_for(data_dir: &Path, scratch: bool) -> Box<dyn KeyStore> {
    if uses_keychain(data_dir, scratch) {
        return Box::new(KeychainKeyStore::new(KEYCHAIN_SERVICE));
    }
    Box::new(FileKeyStore::new(data_dir))
}

#[test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in, it touches the login keychain under a test service name, #4901"]
fn the_keychain_store_round_trips_under_a_test_service() {
    let store = KeychainKeyStore::new("Ardia Sync Key Test w9");
    assert!(store.save(&[3u8; 32], "TESTACCOUNT"));
    assert_eq!(store.load("TESTACCOUNT").unwrap().as_slice(), &[3u8; 32]);
    store.delete("TESTACCOUNT");
    assert!(store.load("TESTACCOUNT").is_none());
}
