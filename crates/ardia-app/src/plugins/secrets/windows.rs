mod text;

use crate::os_secrets::sealed_folder::{CONNECTED_ACCOUNTS, SealedFolder};
use text::text_of;

pub const INDEX_UNREADABLE: &str =
    "Ardia's list of this plugin's saved secrets can't be read, so Ardia leaves it alone.";

pub fn leftover(plugin: &str, count: usize) -> String {
    let _ = plugin;
    match count {
        0 => "Its secrets may still be saved in Ardia's Secrets folder. Remove the plugin again to delete them.".to_owned(),
        1 => "1 secret is still saved in Ardia's Secrets folder. Remove the plugin again to delete it.".to_owned(),
        count => format!(
            "{count} secrets are still saved in Ardia's Secrets folder. Remove the plugin again to delete them."
        ),
    }
}

fn folder() -> SealedFolder {
    crate::os_secrets::real_folder(CONNECTED_ACCOUNTS)
}

pub fn get(account: &str) -> Result<Option<String>, String> {
    folder()
        .load(account)
        .and_then(|found| text_of(found.as_deref().map(Vec::as_slice)))
}

pub fn set(account: &str, value: &str) -> Result<(), String> {
    folder().save(account, value.as_bytes())
}

pub fn delete(account: &str) -> Result<(), String> {
    folder().delete(account)
}
