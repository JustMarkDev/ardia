use std::path::Path;

use ardia_import_readers::chromium_secrets::{Key, derive_key};
use zeroize::Zeroizing;

use crate::import_readers::chromium_secrets::{KeychainItem, keychain_items};

pub fn keychain_secret(items: &[KeychainItem]) -> Result<Zeroizing<Vec<u8>>, String> {
    use security_framework::passwords::get_generic_password;
    let mut last = None;
    for item in items {
        match get_generic_password(&item.service, &item.account) {
            Ok(secret) if !secret.is_empty() => return Ok(Zeroizing::new(secret)),
            Ok(_) => return Err(format!("{} is empty", item.service)),
            Err(error) if error.code() == -25300 => {
                last = Some(format!("No {} item in the Keychain", item.service))
            }
            Err(error) if matches!(error.code(), -128 | -25293 | -25308) => {
                return Err(format!("Access to {} was denied", item.service));
            }
            Err(error) => {
                return Err(format!(
                    "Keychain error {} reading {}",
                    error.code(),
                    item.service
                ));
            }
        }
    }
    Err(last.unwrap_or_else(|| "This browser has no Keychain item".into()))
}

pub fn unlock(browser: &str, _user_data: Option<&Path>) -> Result<Key, String> {
    keychain_secret(&keychain_items(browser)).map(|secret| derive_key(&secret))
}
