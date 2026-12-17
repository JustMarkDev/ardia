use super::*;

#[cfg(target_os = "macos")]
#[path = "platform/macos.rs"]
mod browser;
#[cfg(not(target_os = "macos"))]
mod browser {
    use super::*;

    pub fn dia_tabs_from_dia() -> Option<Result<DiaTabsResult, String>> {
        None
    }

    pub fn read_safari(_plan: &ImportPlan, _home: Option<&Path>) -> Result<ReadProfile, String> {
        Err("Safari can only be imported on a Mac".into())
    }

    pub fn read_dia_sidebar(
        _plan: &ImportPlan,
        _profile: &ImportBrowserProfile,
        _tabs_key: Option<&crate::import_readers::chromium_sessions::SessionKey>,
        _asks: bool,
        _app_kinds: &[&str],
        _read: &mut ReadProfile,
    ) {
    }
}

pub(super) use browser::{dia_tabs_from_dia, read_dia_sidebar, read_safari};

pub(super) fn unlock_refused(name: &str) -> String {
    if cfg!(target_os = "macos") {
        format!(
            "macOS didn't allow access to {name}'s keychain item. Try again, or skip the encrypted data."
        )
    } else if cfg!(target_os = "linux") {
        format!(
            "The system keyring didn't allow access to {name}'s key. Unlock your keyring and try again, or skip the encrypted data."
        )
    } else {
        format!(
            "Windows didn't open {name}'s encryption key for this user. Try again, or skip the encrypted data."
        )
    }
}
