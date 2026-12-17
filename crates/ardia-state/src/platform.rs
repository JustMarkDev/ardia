pub use crate::shortcuts::Platform;

impl Platform {
    pub const ALL: [Platform; 3] = [Platform::Mac, Platform::Windows, Platform::Linux];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChromeBackground {
    LiquidGlass,
    Opaque,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FloatingWindowKind {
    Normal,
    Floating,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlatformCapabilities(Platform);

impl PlatformCapabilities {
    pub const fn for_os(platform: Platform) -> Self {
        Self(platform)
    }

    pub const fn tab_containers(self) -> bool {
        !matches!(self.0, Platform::Windows)
    }

    pub const fn webkit_engine_option(self) -> bool {
        self.0.is_mac()
    }

    pub const fn copy_screenshot(self) -> bool {
        self.0.is_mac()
    }

    pub const fn shared_folder_menus(self) -> bool {
        self.0.is_mac()
    }

    pub const fn safari_import_tile(self) -> bool {
        self.0.is_mac()
    }

    pub const fn async_import_refresh(self) -> bool {
        !self.0.is_mac()
    }

    pub const fn updater_explains_not_set_up(self) -> bool {
        self.0.is_mac()
    }

    pub const fn address_bar_share(self) -> bool {
        self.0.is_mac()
    }

    pub const fn app_icon_tint(self) -> bool {
        self.0.is_mac()
    }

    pub const fn drag_website_header(self) -> bool {
        self.0.is_mac()
    }

    pub const fn app_saves_frames(self) -> bool {
        matches!(self.0, Platform::Windows)
    }

    pub const fn held_pages_follow_the_card(self) -> bool {
        !matches!(self.0, Platform::Linux)
    }

    pub const fn app_handles_undo_redo(self) -> bool {
        !self.0.is_mac()
    }

    pub const fn native_onboarding_desktop(self) -> bool {
        self.0.is_mac()
    }

    pub const fn toolbar_right_menu(self) -> bool {
        matches!(self.0, Platform::Linux)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChromeProfile {
    pub chrome_background: ChromeBackground,
    pub floating_kind: FloatingWindowKind,
    pub inline_delete_profile_dialog: bool,
    pub alert_requires_display: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EdgeStripOverPages {
    LeftToPage,
    InputRegion,
    PageHole,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InputBehavior {
    pub wheel_burst_quiet_hold: bool,
    pub edge_strip_over_pages: EdgeStripOverPages,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlatformProfile {
    pub platform: Platform,
    pub capabilities: PlatformCapabilities,
    pub chrome: ChromeProfile,
    pub input: InputBehavior,
}

impl ChromeProfile {
    pub const fn for_os(platform: Platform) -> Self {
        Self {
            chrome_background: match platform {
                Platform::Mac => ChromeBackground::LiquidGlass,
                Platform::Windows | Platform::Linux => ChromeBackground::Opaque,
            },
            floating_kind: match platform {
                Platform::Linux => FloatingWindowKind::Floating,
                Platform::Mac | Platform::Windows => FloatingWindowKind::Normal,
            },
            inline_delete_profile_dialog: matches!(platform, Platform::Linux),
            alert_requires_display: matches!(platform, Platform::Linux),
        }
    }
}

impl InputBehavior {
    pub const fn for_os(platform: Platform) -> Self {
        Self {
            wheel_burst_quiet_hold: matches!(platform, Platform::Linux),
            edge_strip_over_pages: match platform {
                Platform::Mac => EdgeStripOverPages::LeftToPage,
                Platform::Linux => EdgeStripOverPages::InputRegion,
                Platform::Windows => EdgeStripOverPages::PageHole,
            },
        }
    }
}

impl PlatformProfile {
    pub const fn for_os(platform: Platform) -> Self {
        Self {
            platform,
            capabilities: PlatformCapabilities::for_os(platform),
            chrome: ChromeProfile::for_os(platform),
            input: InputBehavior::for_os(platform),
        }
    }

    pub const fn current() -> Self {
        Self::for_os(Platform::current())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_profiles_capture_each_os_contract() {
        let mac = PlatformProfile::for_os(Platform::Mac);
        assert!(mac.capabilities.tab_containers());
        assert!(mac.capabilities.webkit_engine_option());
        assert!(mac.capabilities.copy_screenshot());
        assert!(mac.capabilities.shared_folder_menus());
        assert!(mac.capabilities.safari_import_tile());
        assert!(!mac.capabilities.async_import_refresh());
        assert!(mac.capabilities.updater_explains_not_set_up());
        assert_eq!(mac.chrome.chrome_background, ChromeBackground::LiquidGlass);
        assert_eq!(mac.chrome.floating_kind, FloatingWindowKind::Normal);
        assert!(!mac.chrome.inline_delete_profile_dialog);
        assert!(!mac.chrome.alert_requires_display);
        assert!(!mac.input.wheel_burst_quiet_hold);
        assert_eq!(
            mac.input.edge_strip_over_pages,
            EdgeStripOverPages::LeftToPage
        );

        let windows = PlatformProfile::for_os(Platform::Windows);
        assert!(!windows.capabilities.tab_containers());
        assert!(!windows.capabilities.webkit_engine_option());
        assert!(!windows.capabilities.copy_screenshot());
        assert!(!windows.capabilities.shared_folder_menus());
        assert!(!windows.capabilities.safari_import_tile());
        assert!(windows.capabilities.async_import_refresh());
        assert!(!windows.capabilities.updater_explains_not_set_up());
        assert!(windows.capabilities.app_saves_frames());
        assert_eq!(windows.chrome.chrome_background, ChromeBackground::Opaque);
        assert_eq!(windows.chrome.floating_kind, FloatingWindowKind::Normal);
        assert!(!windows.chrome.inline_delete_profile_dialog);
        assert!(!windows.chrome.alert_requires_display);
        assert!(!windows.input.wheel_burst_quiet_hold);
        assert_eq!(
            windows.input.edge_strip_over_pages,
            EdgeStripOverPages::PageHole
        );

        let linux = PlatformProfile::for_os(Platform::Linux);
        assert!(linux.capabilities.tab_containers());
        assert!(!linux.capabilities.webkit_engine_option());
        assert!(!linux.capabilities.copy_screenshot());
        assert!(!linux.capabilities.shared_folder_menus());
        assert!(!linux.capabilities.safari_import_tile());
        assert!(linux.capabilities.async_import_refresh());
        assert!(!linux.capabilities.updater_explains_not_set_up());
        assert!(!linux.capabilities.app_saves_frames());
        assert_eq!(linux.chrome.chrome_background, ChromeBackground::Opaque);
        assert_eq!(linux.chrome.floating_kind, FloatingWindowKind::Floating);
        assert!(linux.chrome.inline_delete_profile_dialog);
        assert!(linux.chrome.alert_requires_display);
        assert!(linux.input.wheel_burst_quiet_hold);
        assert_eq!(
            linux.input.edge_strip_over_pages,
            EdgeStripOverPages::InputRegion
        );
    }

    #[test]
    fn current_profile_matches_current_platform() {
        assert_eq!(
            PlatformProfile::current(),
            PlatformProfile::for_os(Platform::current())
        );
    }
}
