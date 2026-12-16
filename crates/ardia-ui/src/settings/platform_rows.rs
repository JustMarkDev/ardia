use ardia_state::shortcuts::{Platform, key_text};

use super::rows::{Options, When};

pub const APP_ICON_PLACES: &str = if cfg!(target_os = "macos") {
    "Shown in the Dock and the app switcher."
} else {
    "Shown on Ardia's windows, in the taskbar and the app switcher."
};

pub const AUTO_UPDATE_TITLE: &str = if cfg!(target_os = "linux") {
    "Download updates automatically"
} else {
    "Install updates automatically"
};
pub(super) const AUTO_UPDATE_EXPLAINS: &str = if cfg!(target_os = "linux") {
    "Downloads updates in the background where Ardia can install them itself."
} else {
    "Installs updates on the next restart."
};

pub(super) const MIDDLE_CLICK_AUTOSCROLL: When = if cfg!(target_os = "macos") {
    When::Always
} else {
    When::Unavailable
};

pub(super) const ADDRESS_BAR_ACTION: Options = if cfg!(target_os = "macos") {
    &[
        ("copyLink", "Copy Link"),
        ("bookmark", "Bookmark"),
        ("share", "Share"),
        ("findOnPage", "Find on Page"),
    ]
} else {
    &[
        ("copyLink", "Copy Link"),
        ("bookmark", "Bookmark"),
        ("findOnPage", "Find on Page"),
    ]
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputCapabilities {
    pub global_shortcut: bool,
    pub haptics: bool,
}

pub fn keys_for(text: &str, platform: Platform) -> String {
    if platform.is_mac() {
        return text.to_owned();
    }
    let text = text
        .replace("⌃Tab", "Ctrl+Tab")
        .replace("⌃1–⌃9", "⌥1–⌥9")
        .replace("⌘Q", "Ctrl+Shift+Q");
    key_text(&text, platform).into_owned()
}

pub fn shown_keys(text: &str) -> gpui::SharedString {
    keys_for(crate::i18n::tr(text), Platform::current()).into()
}
