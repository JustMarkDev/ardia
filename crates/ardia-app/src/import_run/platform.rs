use super::*;
use ardia_platform::OsKind;

#[cfg_attr(target_os = "macos", path = "platform/macos.rs")]
mod browser;

pub(super) use browser::{dia_tabs_from_dia, read_dia_sidebar, read_safari};

pub(super) fn unlock_refused(name: &str) -> String {
    match OsKind::current() {
        OsKind::Mac => format!(
            "macOS didn't allow access to {name}'s keychain item. Try again, or skip the encrypted data."
        ),
        OsKind::Linux => format!(
            "The system keyring didn't allow access to {name}'s key. Unlock your keyring and try again, or skip the encrypted data."
        ),
        OsKind::Windows => format!(
            "Windows didn't open {name}'s encryption key for this user. Try again, or skip the encrypted data."
        ),
    }
}
