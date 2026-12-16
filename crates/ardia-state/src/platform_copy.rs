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

pub const COMPUTER: &str = computer(PLATFORM);
pub const COMPUTER_TITLE: &str = computer_title(PLATFORM);
pub const SECRET_STORE: &str = secret_store(PLATFORM);
pub const FILE_MANAGER: &str = file_manager(PLATFORM);
pub const SHOW_IN_FILE_MANAGER: &str = show_in_file_manager(PLATFORM);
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
            for text in [
                computer(platform),
                computer_title(platform),
                secret_store(platform),
                file_manager(platform),
                os_name(platform),
                kept_on_this_computer(platform),
                synced_folder_examples(platform),
                &format!("this {}", computer(platform)),
                &format!("This {}", computer_title(platform)),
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
    fn the_mac_keeps_its_own_words() {
        assert_eq!(computer(Platform::Mac), "Mac");
        assert_eq!(secret_store(Platform::Mac), "your Keychain");
        assert_eq!(file_manager(Platform::Mac), "Finder");
        assert_eq!(kept_on_this_computer(Platform::Mac), "Kept on this Mac");
        assert!(synced_folder_examples(Platform::Mac).contains("iCloud Drive"));
    }

    #[test]
    fn the_current_platform_picks_its_own_copy() {
        assert_eq!(COMPUTER, computer(Platform::current()));
        assert_eq!(FILE_MANAGER, file_manager(Platform::current()));
        if !cfg!(target_os = "macos") {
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
