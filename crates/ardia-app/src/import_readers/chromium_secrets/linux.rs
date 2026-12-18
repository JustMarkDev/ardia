use std::path::Path;

use ardia_import_readers::chromium_secrets::{Key, keyring_key};

pub fn unlock(browser: &str, _user_data: Option<&Path>) -> Result<Key, String> {
    use crate::os_secrets::secret_service::{Failure, chromium};
    let storage = chromium::safe_storage(browser).ok_or("This browser has no Safe Storage key")?;
    match chromium::keyring_secret(storage) {
        Ok(found) => Ok(keyring_key(found.as_deref().map(Vec::as_slice))),
        Err(Failure::Locked) => Err("The system keyring is locked".into()),
        Err(Failure::NoService(_)) => Ok(keyring_key(None)),
        Err(other) => Err(format!(
            "The system keyring didn't allow access to {}'s Safe Storage key: {}",
            storage.product,
            other.message()
        )),
    }
}
