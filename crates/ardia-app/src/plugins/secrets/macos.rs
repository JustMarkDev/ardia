use crate::plugins::secrets::{
    EARLIER_PLUGIN_KEYCHAIN_SERVICE, PLUGIN_KEYCHAIN_SERVICE, read_moving_earlier,
};
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};

const NOT_FOUND: i32 = -25300;

pub const INDEX_UNREADABLE: &str =
    "The Keychain's list of this plugin's secrets can't be read, so Ardia leaves it alone.";

pub fn leftover(plugin: &str, count: usize) -> String {
    match count {
        0 => format!(
            "Its secrets may still be in your Keychain, under ardia.plugin.{plugin}. Delete them in Keychain Access."
        ),
        1 => format!(
            "1 secret is still in your Keychain, under ardia.plugin.{plugin}. Delete it in Keychain Access."
        ),
        count => format!(
            "{count} secrets are still in your Keychain, under ardia.plugin.{plugin}. Delete them in Keychain Access."
        ),
    }
}

fn get_from(service: &str, account: &str) -> Result<Option<String>, String> {
    match get_generic_password(service, account) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(e) if e.code() == NOT_FOUND => Ok(None),
        Err(e) => Err(format!("The Keychain refused: {e}")),
    }
}

pub fn get(account: &str) -> Result<Option<String>, String> {
    read_moving_earlier(
        || get_from(PLUGIN_KEYCHAIN_SERVICE, account),
        || get_from(EARLIER_PLUGIN_KEYCHAIN_SERVICE, account),
        |value| set(account, value),
        || match delete_generic_password(EARLIER_PLUGIN_KEYCHAIN_SERVICE, account) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == NOT_FOUND => Ok(()),
            Err(e) => Err(format!("The Keychain refused: {e}")),
        },
    )
}

pub fn set(account: &str, value: &str) -> Result<(), String> {
    set_generic_password(PLUGIN_KEYCHAIN_SERVICE, account, value.as_bytes())
        .map_err(|e| format!("The Keychain refused: {e}"))
}

pub fn delete(account: &str) -> Result<(), String> {
    for service in [PLUGIN_KEYCHAIN_SERVICE, EARLIER_PLUGIN_KEYCHAIN_SERVICE] {
        match delete_generic_password(service, account) {
            Ok(()) => {}
            Err(e) if e.code() == NOT_FOUND => {}
            Err(e) => return Err(format!("The Keychain refused: {e}")),
        }
    }
    Ok(())
}
