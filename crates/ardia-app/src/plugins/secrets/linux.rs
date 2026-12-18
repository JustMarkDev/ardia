mod text;

use crate::os_secrets::secret_service::{self, CONNECTED_ACCOUNTS};
use text::text_of;

pub const INDEX_UNREADABLE: &str =
    "The keyring's list of this plugin's secrets can't be read, so Ardia leaves it alone.";

pub fn leftover(plugin: &str, count: usize) -> String {
    match count {
        0 => format!(
            "Its secrets may still be in your keyring, under ardia.plugin.{plugin}. Delete them in Passwords and Keys or KWalletManager."
        ),
        1 => format!(
            "1 secret is still in your keyring, under ardia.plugin.{plugin}. Delete it in Passwords and Keys or KWalletManager."
        ),
        count => format!(
            "{count} secrets are still in your keyring, under ardia.plugin.{plugin}. Delete them in Passwords and Keys or KWalletManager."
        ),
    }
}

pub fn get(account: &str) -> Result<Option<String>, String> {
    secret_service::lookup(&CONNECTED_ACCOUNTS, account)
        .map_err(|failure| failure.message())
        .and_then(|found| text_of(found.as_deref().map(Vec::as_slice)))
}

pub fn set(account: &str, value: &str) -> Result<(), String> {
    secret_service::store(&CONNECTED_ACCOUNTS, account, value.as_bytes())
        .map_err(|failure| failure.message())
}

pub fn delete(account: &str) -> Result<(), String> {
    secret_service::clear(&CONNECTED_ACCOUNTS, account).map_err(|failure| failure.message())
}
