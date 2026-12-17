use ardia_state::platform::{Platform, PlatformProfile};
use ardia_state::shortcuts::key_text;

use super::rows::{Options, When};

pub const APP_ICON_PLACES: &str = crate::platform_copy::APP_ICON_PLACES;

pub const AUTO_UPDATE_TITLE: &str = crate::platform_copy::AUTO_UPDATE_TITLE;
pub(super) const AUTO_UPDATE_EXPLAINS: &str = crate::platform_copy::AUTO_UPDATE_EXPLAINS;

pub(super) const MAC_ONLY: When = if PlatformProfile::current().platform.is_mac() {
    When::Always
} else {
    When::Unavailable
};

pub(super) const fn address_bar_action_for(platform: Platform) -> Options {
    if PlatformProfile::for_os(platform)
        .capabilities
        .address_bar_share()
    {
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
    }
}

pub(super) const ADDRESS_BAR_ACTION: Options = address_bar_action_for(Platform::current());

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
