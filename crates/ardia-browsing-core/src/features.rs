#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    Desktop,
    Ios,
    Android,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Capability {
    SharedCore,
    WebPageScripts,
    PluginShell,
    PictureInPicture,
    SystemSync,
    MultiWindow,
    ChromiumExtensions,
    DesktopSidebar,
    LiquidGlass,
    MaterialYou,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MobileSupport {
    Automatic,
    Adapted,
    DesktopOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FeatureArea {
    Browsing,
    Appearance,
    Privacy,
    Omnibox,
    Sync,
    PageActions,
    Plugins,
    WindowChrome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeatureSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub area: FeatureArea,
    pub mobile_support: MobileSupport,
    pub required_capabilities: &'static [Capability],
    pub desktop_setting_key: Option<&'static str>,
    pub mobile_setting_key: Option<&'static str>,
    pub desktop_only_reason: Option<&'static str>,
}

const DESKTOP_CAPABILITIES: &[Capability] = &[
    Capability::SharedCore,
    Capability::WebPageScripts,
    Capability::PluginShell,
    Capability::PictureInPicture,
    Capability::SystemSync,
    Capability::MultiWindow,
    Capability::ChromiumExtensions,
    Capability::DesktopSidebar,
    Capability::LiquidGlass,
];

const IOS_CAPABILITIES: &[Capability] = &[
    Capability::SharedCore,
    Capability::WebPageScripts,
    Capability::PictureInPicture,
    Capability::SystemSync,
    Capability::LiquidGlass,
];

const ANDROID_CAPABILITIES: &[Capability] = &[
    Capability::SharedCore,
    Capability::WebPageScripts,
    Capability::PictureInPicture,
    Capability::SystemSync,
    Capability::MaterialYou,
];

impl Platform {
    #[must_use]
    pub const fn capabilities(self) -> &'static [Capability] {
        match self {
            Self::Desktop => DESKTOP_CAPABILITIES,
            Self::Ios => IOS_CAPABILITIES,
            Self::Android => ANDROID_CAPABILITIES,
        }
    }

    #[must_use]
    pub fn supports(self, capability: Capability) -> bool {
        self.capabilities().contains(&capability)
    }

    #[must_use]
    pub const fn is_mobile(self) -> bool {
        matches!(self, Self::Ios | Self::Android)
    }
}

impl FeatureSpec {
    #[must_use]
    pub fn is_available_on(&self, platform: Platform) -> bool {
        if platform.is_mobile() && self.mobile_support == MobileSupport::DesktopOnly {
            return false;
        }
        self.required_capabilities
            .iter()
            .all(|capability| platform.supports(*capability))
    }

    #[must_use]
    pub const fn setting_key_for(&self, platform: Platform) -> Option<&'static str> {
        match platform {
            Platform::Desktop => self.desktop_setting_key,
            Platform::Ios | Platform::Android => self.mobile_setting_key,
        }
    }
}

pub const FEATURES: &[FeatureSpec] = &[
    FeatureSpec {
        id: "adaptive_dark",
        title: "Adaptive Dark",
        area: FeatureArea::Appearance,
        mobile_support: MobileSupport::Automatic,
        required_capabilities: &[Capability::SharedCore, Capability::WebPageScripts],
        desktop_setting_key: Some("adaptiveDarkMode"),
        mobile_setting_key: Some("browsing.nightShade"),
        desktop_only_reason: None,
    },
    FeatureSpec {
        id: "air_traffic",
        title: "Air Traffic Control",
        area: FeatureArea::Browsing,
        mobile_support: MobileSupport::Automatic,
        required_capabilities: &[Capability::SharedCore],
        desktop_setting_key: None,
        mobile_setting_key: None,
        desktop_only_reason: None,
    },
    FeatureSpec {
        id: "content_blocking",
        title: "Content Blocking",
        area: FeatureArea::Privacy,
        mobile_support: MobileSupport::Automatic,
        required_capabilities: &[Capability::SharedCore],
        desktop_setting_key: None,
        mobile_setting_key: Some("blocking.enabled"),
        desktop_only_reason: None,
    },
    FeatureSpec {
        id: "hidden_elements",
        title: "Element Zap",
        area: FeatureArea::PageActions,
        mobile_support: MobileSupport::Automatic,
        required_capabilities: &[Capability::SharedCore, Capability::WebPageScripts],
        desktop_setting_key: None,
        mobile_setting_key: None,
        desktop_only_reason: None,
    },
    FeatureSpec {
        id: "reading_list",
        title: "Reading List",
        area: FeatureArea::Browsing,
        mobile_support: MobileSupport::Automatic,
        required_capabilities: &[Capability::SharedCore],
        desktop_setting_key: None,
        mobile_setting_key: None,
        desktop_only_reason: None,
    },
    FeatureSpec {
        id: "reader_mode",
        title: "Reader Mode",
        area: FeatureArea::PageActions,
        mobile_support: MobileSupport::Adapted,
        required_capabilities: &[Capability::SharedCore, Capability::WebPageScripts],
        desktop_setting_key: Some("readerFont"),
        mobile_setting_key: Some("reader.serif"),
        desktop_only_reason: None,
    },
    FeatureSpec {
        id: "omnibox_suggestions",
        title: "Omnibox Suggestions",
        area: FeatureArea::Omnibox,
        mobile_support: MobileSupport::Automatic,
        required_capabilities: &[Capability::SharedCore],
        desktop_setting_key: Some("searchSuggestions"),
        mobile_setting_key: Some("browsing.searchSuggestions"),
        desktop_only_reason: None,
    },
    FeatureSpec {
        id: "site_searches",
        title: "Site Searches",
        area: FeatureArea::Omnibox,
        mobile_support: MobileSupport::Automatic,
        required_capabilities: &[Capability::SharedCore],
        desktop_setting_key: Some("customSiteSearches"),
        mobile_setting_key: Some("search.customSiteSearches"),
        desktop_only_reason: None,
    },
    FeatureSpec {
        id: "theme_editing",
        title: "Space Themes",
        area: FeatureArea::Appearance,
        mobile_support: MobileSupport::Adapted,
        required_capabilities: &[Capability::SharedCore],
        desktop_setting_key: Some("appearance"),
        mobile_setting_key: Some("settings.schemeChoice"),
        desktop_only_reason: None,
    },
    FeatureSpec {
        id: "sync_spaces",
        title: "Ardia Sync",
        area: FeatureArea::Sync,
        mobile_support: MobileSupport::Adapted,
        required_capabilities: &[Capability::SharedCore, Capability::SystemSync],
        desktop_setting_key: None,
        mobile_setting_key: None,
        desktop_only_reason: None,
    },
    FeatureSpec {
        id: "picture_in_picture",
        title: "Picture in Picture",
        area: FeatureArea::PageActions,
        mobile_support: MobileSupport::Adapted,
        required_capabilities: &[Capability::WebPageScripts, Capability::PictureInPicture],
        desktop_setting_key: Some("autoPictureInPicture"),
        mobile_setting_key: Some("media.autoPictureInPicture"),
        desktop_only_reason: None,
    },
    FeatureSpec {
        id: "plugins_shell",
        title: "Plugins",
        area: FeatureArea::Plugins,
        mobile_support: MobileSupport::Adapted,
        required_capabilities: &[Capability::SharedCore, Capability::PluginShell],
        desktop_setting_key: None,
        mobile_setting_key: None,
        desktop_only_reason: None,
    },
    FeatureSpec {
        id: "multi_window",
        title: "Multiple Windows",
        area: FeatureArea::WindowChrome,
        mobile_support: MobileSupport::DesktopOnly,
        required_capabilities: &[Capability::MultiWindow],
        desktop_setting_key: None,
        mobile_setting_key: None,
        desktop_only_reason: Some("Phone apps run in a single primary viewport"),
    },
    FeatureSpec {
        id: "desktop_sidebar",
        title: "Sidebar Layout",
        area: FeatureArea::WindowChrome,
        mobile_support: MobileSupport::DesktopOnly,
        required_capabilities: &[Capability::DesktopSidebar],
        desktop_setting_key: Some("sidebarSide"),
        mobile_setting_key: None,
        desktop_only_reason: Some("Mobile uses bottom bar and deck navigation"),
    },
    FeatureSpec {
        id: "chromium_extensions",
        title: "Browser Extensions",
        area: FeatureArea::Plugins,
        mobile_support: MobileSupport::DesktopOnly,
        required_capabilities: &[Capability::ChromiumExtensions],
        desktop_setting_key: None,
        mobile_setting_key: None,
        desktop_only_reason: Some("Mobile webviews do not host Chromium MV3 extensions"),
    },
];

#[must_use]
pub const fn all_features() -> &'static [FeatureSpec] {
    FEATURES
}

#[must_use]
pub fn features_for_platform(platform: Platform) -> Vec<&'static FeatureSpec> {
    FEATURES
        .iter()
        .filter(|feature| feature.is_available_on(platform))
        .collect()
}

#[must_use]
pub fn find_feature(id: &str) -> Option<&'static FeatureSpec> {
    FEATURES.iter().find(|feature| feature.id == id)
}

#[must_use]
pub fn is_feature_available(id: &str, platform: Platform) -> bool {
    find_feature(id).is_some_and(|feature| feature.is_available_on(platform))
}

pub fn validate_catalog() -> Result<(), &'static str> {
    for (index, feature) in FEATURES.iter().enumerate() {
        if feature.id.is_empty() {
            return Err("feature id must not be empty");
        }
        if feature.title.is_empty() {
            return Err("feature title must not be empty");
        }
        if feature.required_capabilities.is_empty() {
            return Err("feature must declare at least one capability");
        }
        for other in FEATURES.iter().skip(index + 1) {
            if other.id == feature.id {
                return Err("duplicate feature id");
            }
        }
        match feature.mobile_support {
            MobileSupport::DesktopOnly => {
                if feature
                    .desktop_only_reason
                    .is_none_or(|reason| reason.trim().is_empty())
                {
                    return Err("desktop-only feature must include a non-empty reason");
                }
            }
            MobileSupport::Automatic | MobileSupport::Adapted => {
                if feature.desktop_only_reason.is_some() {
                    return Err("mobile-supported feature must not carry a desktop_only_reason");
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_invariants_hold() {
        assert_eq!(validate_catalog(), Ok(()));
    }

    #[test]
    fn desktop_only_features_never_appear_on_mobile() {
        for feature in all_features() {
            if feature.mobile_support == MobileSupport::DesktopOnly {
                assert!(!feature.is_available_on(Platform::Ios), "{}", feature.id);
                assert!(
                    !feature.is_available_on(Platform::Android),
                    "{}",
                    feature.id
                );
            }
        }
    }

    #[test]
    fn shared_core_features_flow_to_all_platforms() {
        for id in [
            "adaptive_dark",
            "air_traffic",
            "content_blocking",
            "hidden_elements",
            "reading_list",
            "omnibox_suggestions",
            "site_searches",
            "theme_editing",
            "sync_spaces",
        ] {
            assert!(is_feature_available(id, Platform::Desktop), "{id}");
            assert!(is_feature_available(id, Platform::Ios), "{id}");
            assert!(is_feature_available(id, Platform::Android), "{id}");
        }
    }

    #[test]
    fn plugins_shell_stays_gated_until_mobile_supports_plugin_shell() {
        assert!(is_feature_available("plugins_shell", Platform::Desktop));
        assert!(!is_feature_available("plugins_shell", Platform::Ios));
        assert!(!is_feature_available("plugins_shell", Platform::Android));
    }

    #[test]
    fn platform_lists_are_non_empty() {
        assert_ne!(features_for_platform(Platform::Desktop).len(), 0);
        assert_ne!(features_for_platform(Platform::Ios).len(), 0);
        assert_ne!(features_for_platform(Platform::Android).len(), 0);
    }
}
