pub use crate::shortcuts::Platform;

pub const PLATFORM: Platform = Platform::current();

pub const fn computer(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "Mac",
        Platform::Windows => "PC",
        Platform::Linux => "computer",
    }
}

pub const fn computer_title(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "Mac",
        Platform::Windows => "PC",
        Platform::Linux => "Computer",
    }
}

pub const fn secret_store(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "your Keychain",
        Platform::Windows => "Windows protected storage",
        Platform::Linux => "your keyring",
    }
}

pub const fn file_manager(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "Finder",
        Platform::Windows => "File Explorer",
        Platform::Linux => "Files",
    }
}

pub const fn show_in_file_manager(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "Show in Finder",
        Platform::Windows => "Show in File Explorer",
        Platform::Linux => "Show in Files",
    }
}

pub const fn reveal_in_file_manager_label(platform: Platform) -> &'static str {
    show_in_file_manager(platform)
}

pub const fn move_to_trash_label(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac | Platform::Linux => "Move to Trash",
        Platform::Windows => "Move to Recycle Bin",
    }
}

pub const fn trash_noun(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac | Platform::Linux => "Trash",
        Platform::Windows => "Recycle Bin",
    }
}

pub const fn app_icon_places(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "Shown in the Dock and the app switcher.",
        Platform::Windows | Platform::Linux => {
            "Shown on Ardia's windows, in the taskbar and the app switcher."
        }
    }
}

pub const fn auto_update_title(platform: Platform) -> &'static str {
    match platform {
        Platform::Linux => "Download updates automatically",
        Platform::Mac | Platform::Windows => "Install updates automatically",
    }
}

pub const fn auto_update_explains(platform: Platform) -> &'static str {
    match platform {
        Platform::Linux => {
            "Downloads updates in the background where Ardia can install them itself."
        }
        Platform::Mac | Platform::Windows => "Installs updates on the next restart.",
    }
}

pub const fn alt_key_label(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "⌥",
        Platform::Windows | Platform::Linux => "Alt",
    }
}

pub const fn extension_folder_stays(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "The extension's folder stays on your Mac.",
        Platform::Windows | Platform::Linux => "The extension's folder stays on your computer.",
    }
}

pub const fn no_browsers_to_import(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "No other browsers with data to import were found on this Mac.",
        Platform::Windows | Platform::Linux => {
            "No other browsers with data to import were found on this computer."
        }
    }
}

pub const fn found_on_this_computer(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "Found on this Mac",
        Platform::Windows => "Found on this PC",
        Platform::Linux => "Found on this computer",
    }
}

pub const fn open_at_login_approval(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "Allow it in System Settings › General › Login Items.",
        Platform::Windows => "Allow it in Windows Settings › Apps › Startup.",
        Platform::Linux => "Allow it in your desktop's startup settings.",
    }
}

pub fn import_unlock_copy(
    platform: Platform,
    app: &str,
    service: &str,
    browser_name: &str,
    many: bool,
) -> (String, String) {
    match platform {
        Platform::Linux => (
            format!(
                "Some data is encrypted, so your keyring may ask you to unlock it to bring the data securely into {app}."
            ),
            format!(
                "{app} reads {browser_name}'s Safe Storage key from your keyring (GNOME Keyring, KWallet or another Secret Service): it's the key {browser_name} encrypts passwords, cookies, cards and open tabs with. Your data stays on this computer."
            ),
        ),
        Platform::Windows => (
            format!(
                "Some data is encrypted. Windows opens it for your user account, so {app} brings it in securely without asking for a password."
            ),
            format!(
                "{app} reads the key {browser_name} keeps in its Local State, sealed to your Windows account: it's the key {browser_name} encrypts passwords, cookies, cards and open tabs with. Your data stays on this PC."
            ),
        ),
        Platform::Mac => {
            let lead = if many {
                "Some data is encrypted, so macOS will ask for your computer password once for each selected profile."
                    .to_owned()
            } else {
                format!(
                    "Some data is encrypted, so macOS will ask for your computer password to bring it securely into {app}."
                )
            };
            let detail = format!(
                "macOS may ask whether {app} can use “{service}” from your keychain: it's the key {browser_name} encrypts passwords, cookies, cards and open tabs with. Click Allow. Your data stays on this Mac."
            );
            (lead, detail)
        }
    }
}

pub const fn os_name(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "macOS",
        Platform::Windows => "Windows",
        Platform::Linux => "Linux",
    }
}

pub const fn kept_on_this_computer(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "Kept on this Mac",
        Platform::Windows => "Kept on this PC",
        Platform::Linux => "Kept on this computer",
    }
}

pub const fn synced_folder_examples(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "like one in iCloud Drive or Dropbox",
        Platform::Windows | Platform::Linux => "like OneDrive, Dropbox, Google Drive, or Syncthing",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlatformCopy {
    pub platform: Platform,
    pub computer: &'static str,
    pub computer_title: &'static str,
    pub secret_store: &'static str,
    pub file_manager: &'static str,
    pub reveal_in_file_manager_label: &'static str,
    pub move_to_trash_label: &'static str,
    pub trash_noun: &'static str,
    pub app_icon_places: &'static str,
    pub auto_update_title: &'static str,
    pub auto_update_explains: &'static str,
    pub alt_key_label: &'static str,
    pub extension_folder_stays: &'static str,
    pub no_browsers_to_import: &'static str,
    pub found_on_this_computer: &'static str,
    pub open_at_login_approval: &'static str,
    pub os_name: &'static str,
    pub kept_on_this_computer: &'static str,
    pub synced_folder_examples: &'static str,
}

impl PlatformCopy {
    pub const fn for_os(platform: Platform) -> Self {
        Self {
            platform,
            computer: computer(platform),
            computer_title: computer_title(platform),
            secret_store: secret_store(platform),
            file_manager: file_manager(platform),
            reveal_in_file_manager_label: reveal_in_file_manager_label(platform),
            move_to_trash_label: move_to_trash_label(platform),
            trash_noun: trash_noun(platform),
            app_icon_places: app_icon_places(platform),
            auto_update_title: auto_update_title(platform),
            auto_update_explains: auto_update_explains(platform),
            alt_key_label: alt_key_label(platform),
            extension_folder_stays: extension_folder_stays(platform),
            no_browsers_to_import: no_browsers_to_import(platform),
            found_on_this_computer: found_on_this_computer(platform),
            open_at_login_approval: open_at_login_approval(platform),
            os_name: os_name(platform),
            kept_on_this_computer: kept_on_this_computer(platform),
            synced_folder_examples: synced_folder_examples(platform),
        }
    }

    pub const fn current() -> Self {
        Self::for_os(PLATFORM)
    }

    pub fn import_unlock_copy(
        &self,
        app: &str,
        service: &str,
        browser_name: &str,
        many: bool,
    ) -> (String, String) {
        import_unlock_copy(self.platform, app, service, browser_name, many)
    }
}

pub const COMPUTER: &str = computer(PLATFORM);
pub const COMPUTER_TITLE: &str = computer_title(PLATFORM);
pub const SECRET_STORE: &str = secret_store(PLATFORM);
pub const FILE_MANAGER: &str = file_manager(PLATFORM);
pub const SHOW_IN_FILE_MANAGER: &str = show_in_file_manager(PLATFORM);
pub const MOVE_TO_TRASH: &str = move_to_trash_label(PLATFORM);
pub const TRASH_NOUN: &str = trash_noun(PLATFORM);
pub const APP_ICON_PLACES: &str = app_icon_places(PLATFORM);
pub const AUTO_UPDATE_TITLE: &str = auto_update_title(PLATFORM);
pub const AUTO_UPDATE_EXPLAINS: &str = auto_update_explains(PLATFORM);
pub const ALT_KEY_LABEL: &str = alt_key_label(PLATFORM);
pub const OS_NAME: &str = os_name(PLATFORM);

pub const MAC_ONLY_WORDS: [&str; 7] = [
    "iCloud",
    "this Mac",
    "This Mac",
    "System Settings",
    "Finder",
    "Keychain",
    "macOS",
];

pub fn mac_only_words_in(text: &str) -> Vec<&'static str> {
    MAC_ONLY_WORDS
        .into_iter()
        .filter(|word| text.contains(word))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OTHERS: [Platform; 2] = [Platform::Windows, Platform::Linux];

    #[test]
    fn windows_and_linux_copy_never_names_mac_only_things() {
        for platform in OTHERS {
            let copy = PlatformCopy::for_os(platform);
            let (unlock_lead, unlock_detail) =
                copy.import_unlock_copy("Ardia", "Chrome Safe Storage", "Chrome", true);
            for text in [
                copy.computer,
                copy.computer_title,
                copy.secret_store,
                copy.file_manager,
                copy.reveal_in_file_manager_label,
                copy.move_to_trash_label,
                copy.trash_noun,
                copy.app_icon_places,
                copy.auto_update_title,
                copy.auto_update_explains,
                copy.alt_key_label,
                copy.extension_folder_stays,
                copy.no_browsers_to_import,
                copy.found_on_this_computer,
                copy.open_at_login_approval,
                copy.os_name,
                copy.kept_on_this_computer,
                copy.synced_folder_examples,
                &unlock_lead,
                &unlock_detail,
                &format!("this {}", copy.computer),
                &format!("This {}", copy.computer_title),
            ] {
                assert_eq!(
                    mac_only_words_in(text),
                    Vec::<&str>::new(),
                    "{platform:?}: {text}"
                );
                assert!(!text.contains("Mac"), "{platform:?}: {text}");
            }
        }
    }

    #[test]
    fn file_manager_and_trash_labels_fit_each_platform() {
        let mac = PlatformCopy::for_os(Platform::Mac);
        assert_eq!(mac.reveal_in_file_manager_label, "Show in Finder");
        assert_eq!(mac.move_to_trash_label, "Move to Trash");
        assert_eq!(mac.trash_noun, "Trash");
        assert_eq!(mac.alt_key_label, "⌥");

        let windows = PlatformCopy::for_os(Platform::Windows);
        assert_eq!(
            windows.reveal_in_file_manager_label,
            "Show in File Explorer"
        );
        assert_eq!(windows.move_to_trash_label, "Move to Recycle Bin");
        assert_eq!(windows.trash_noun, "Recycle Bin");
        assert_eq!(windows.alt_key_label, "Alt");

        let linux = PlatformCopy::for_os(Platform::Linux);
        assert_eq!(linux.reveal_in_file_manager_label, "Show in Files");
        assert_eq!(linux.move_to_trash_label, "Move to Trash");
        assert_eq!(linux.trash_noun, "Trash");
        assert_eq!(linux.alt_key_label, "Alt");
    }

    #[test]
    fn the_mac_keeps_its_own_words() {
        assert_eq!(computer(Platform::Mac), "Mac");
        assert_eq!(secret_store(Platform::Mac), "your Keychain");
        assert_eq!(file_manager(Platform::Mac), "Finder");
        assert_eq!(kept_on_this_computer(Platform::Mac), "Kept on this Mac");
        assert!(synced_folder_examples(Platform::Mac).contains("iCloud Drive"));
    }

    #[test]
    fn the_current_platform_picks_its_own_copy() {
        let current = PlatformCopy::current();
        assert_eq!(current, PlatformCopy::for_os(Platform::current()));
        assert_eq!(COMPUTER, computer(Platform::current()));
        assert_eq!(FILE_MANAGER, file_manager(Platform::current()));
        assert_eq!(MOVE_TO_TRASH, move_to_trash_label(Platform::current()));
        assert_eq!(TRASH_NOUN, trash_noun(Platform::current()));
        if !Platform::current().is_mac() {
            for text in [
                COMPUTER,
                COMPUTER_TITLE,
                SECRET_STORE,
                FILE_MANAGER,
                OS_NAME,
            ] {
                assert_eq!(mac_only_words_in(text), Vec::<&str>::new(), "{text}");
            }
        }
    }
}
