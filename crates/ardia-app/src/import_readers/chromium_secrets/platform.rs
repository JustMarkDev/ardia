use std::path::Path;

use ardia_import_readers::chromium_secrets::Key;

pub fn unlock(_browser: &str, _user_data: Option<&Path>) -> Result<Key, String> {
    Err("Encrypted data can't be unlocked here".into())
}
