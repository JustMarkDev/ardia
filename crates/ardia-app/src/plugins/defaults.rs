use serde_json::Value;

pub const CONFIG_FILE: &str = "config.json";

pub const CONFIG_SETTING_KEYS: &[&str] = &[
    "warnBeforeQuitting",
    "warnBeforeClosingWindow",
    "restoreSession",
    "restoreTabsUnloaded",
    "separateDownloadFolders",
    "searchEngine",
    "searchSuggestions",
    "commandBarHistory",
    "commandBarSwitchToTab",
    "showSelectionSearch",
    "blockNotificationRequests",
    "tabLayout",
    "autoHideTabs",
    "sidebarSide",
    "hideToolbarWhileScrolling",
    "newTabPosition",
    "newTabButtonPosition",
    "tabStripMode",
    "showTabMenuButton",
    "appLinksFirst",
    "newTabOpens",
    "warnBeforeClosingLastTab",
    "afterClosingTab",
    "tabSwitcherOrder",
    "tabSwitcherProfiles",
    "tabSwitcherView",
    "undoReopensClosedTab",
    "warnBeforeMovingTabsToProfile",
    "shareTabsAcrossWindows",
    "tabReorderHaptics",
    "swipeBetweenTabs",
    "extendWebsiteColor",
    "cmdClickCreatesTabGroup",
    "optShiftClickOpensInGroup",
    "peekModifier",
    "peekLinksToOtherSites",
    "newTabLinksOpenIn",
    "switchToExistingTab",
    "popupsOpenAsTabs",
    "peekButtons",
    "splitLinkModifier",
    "autoGroupMeetingTabs",
    "cleanUpInactiveTabsAfterMinutes",
    "suggestCleanUp",
    "mutedSites",
    "showUnreadCounts",
    "showTopAppBadges",
    "showTabHoverMenu",
    "showFullUrlInTabHoverMenu",
    "closedTopAppTiles",
    "topAppFolders",
    "unreadHiddenSites",
    "neverTranslateSites",
    "developerModeSites",
    "pinnedTabsReopenAtPinnedUrl",
    "autoPictureInPicture",
    "pipCaptionSize",
    "pipCaptionOpacity",
    "pipCaptionWeight",
    "pipCaptionPosition",
    "pipCaptionLines",
    "playingNowAcrossProfiles",
    "sidebarMediaControls",
    "commandScrollZoom",
    "defaultPageZoom",
    "blockAutoplayEverywhere",
    "videoUpscaling",
    "sidebarWidth",
    "showSidebarButton",
    "showClearButton",
    "tidyTabs",
    "balancedTopApps",
    "selectedTabGlow",
    "interfaceScale",
    "language",
    "sidebarTextSize",
    "sidebarTextContrast",
    "selectedTopApp",
    "elementOutlines",
    "interfaceStyle",
    "windowButtons",
    "glassTintWithTheme",
    "glassTintAmount",
    "appIconTintWithTheme",
    "fadeUnloadedTabs",
    "strikeSleepingTabs",
    "warnBeforeClosingTabGroup",
    "batterySaverWhen",
    "memorySaver",
    "memorySaverMode",
    "sleepUnusedTabsAfter",
    "busyTabWarnings",
    "loadProfilesWhenOpened",
    "unloadProfilesAfter",
    "keepActiveSites",
    "extensionSidePanelWidth",
    "showFullUrl",
    "showBookmarks",
    "bookmarksBar",
    "bookmarksImportDismissed",
    "copyUrlHintsShown",
    "appearance",
    "adaptiveDarkMode",
    "adaptiveDarkModeSites",
    "pageScrollBars",
    "addressBar",
    "compactToolbar",
    "addressBarButtons",
    "addressBarAction",
    "borderlessMode",
    "tabCornerRadius",
    "minimalismMode",
    "minimalismPinnedIcons",
    "pageFrame",
    "pageFrameZeroInFullScreen",
    "pageFrameZeroWhenTabsHidden",
    "dragWindowFromAnySite",
    "slidingTabHighlight",
    "commandBarPlacement",
    "newTabCommandBar",
    "commandBarShowPinned",
    "spacesFollowAppearance",
    "adaptTextToColor",
    "showProfileDots",
    "mouseButtonsSwitchProfiles",
    "shortcuts",
    "mouseShortcuts",
    "mouseGestures",
    "middleClickAutoscroll",
    "openLinksInLittleArdia",
    "openLinksInApps",
    "littleArdiaOpensNewTabLinks",
    "littleArdiaShortcutFromAnyApp",
    "littleArdiaSize",
    "omniboxProviders",
    "launchActions",
    "commandBarStart",
    "pressMotion",
    "folderStyle",
    "liveFolderIcon",
    "readerTextSize",
    "readerFont",
];

pub fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same_value(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| same_value(v, w)))
        }
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ardia_state::settings::Settings;

    use super::*;

    #[test]
    fn the_allowlist_matches_the_old_config_keys() {
        let unique: BTreeSet<&str> = CONFIG_SETTING_KEYS.iter().copied().collect();
        assert_eq!(unique.len(), CONFIG_SETTING_KEYS.len());
        let settings = Settings::default();
        for key in CONFIG_SETTING_KEYS {
            assert!(settings.get(key).is_some(), "unknown config key {key}");
        }
    }
}
