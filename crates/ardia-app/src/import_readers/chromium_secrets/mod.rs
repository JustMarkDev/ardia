#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;

pub use ardia_import_readers::chromium_secrets::*;
pub use platform::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeychainItem {
    pub service: String,
    pub account: String,
}

pub fn keychain_items(browser: &str) -> Vec<KeychainItem> {
    crate::import::definition(browser)
        .map(|definition| definition.keychain_items())
        .unwrap_or_default()
        .into_iter()
        .map(|(service, account)| KeychainItem { service, account })
        .collect()
}

pub fn keychain_service(browser: &str) -> Option<String> {
    keychain_items(browser)
        .first()
        .map(|item| item.service.clone())
}

#[cfg(test)]
mod tests {
    use super::keychain_service;

    #[test]
    fn browsers_name_their_keychain_items() {
        assert_eq!(
            keychain_service("chrome").as_deref(),
            Some("Chrome Safe Storage")
        );
        assert_eq!(keychain_service("arc").as_deref(), Some("Arc Safe Storage"));
        assert_eq!(keychain_service("safari"), None);
    }
}
