use crate::host::ProfileFlagKind as Flag;
use crate::host::UtilityWindowKind;
use crate::primitives::icons::Icon;
use ardia_state::settings::{OnLaunch, Settings};

#[cfg(test)]
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pane {
    General,
    Profiles,
    Tabs,
    Appearance,
    Automations,
    Plugins,
    Shortcuts,
    Advanced,
}

const SECTION_ALIASES: [(&str, Pane); 19] = [
    ("people", Pane::Profiles),
    ("manageprofile", Pane::Profiles),
    ("syncsetup", Pane::General),
    ("sync", Pane::General),
    ("privacy", Pane::General),
    ("addresses", Pane::Profiles),
    ("payments", Pane::Profiles),
    ("cards", Pane::Profiles),
    ("autofill", Pane::Profiles),
    ("passwords", Pane::Profiles),
    ("extensions", Pane::Profiles),
    ("sites", Pane::Profiles),
    ("sitesettings", Pane::Profiles),
    ("search", Pane::General),
    ("searchengines", Pane::General),
    ("airtraffic", Pane::Automations),
    ("livefolders", Pane::Automations),
    ("calendar", Pane::Automations),
    ("engines", Pane::Advanced),
];

impl Pane {
    pub fn from_section(section: &str) -> Option<Pane> {
        let section = section.to_lowercase();
        SECTION_ALIASES
            .iter()
            .find(|(alias, _)| *alias == section)
            .map(|(_, pane)| *pane)
            .or_else(|| {
                Pane::ALL
                    .into_iter()
                    .find(|pane| pane.title().eq_ignore_ascii_case(&section))
            })
    }

    pub const ALL: [Pane; 8] = [
        Pane::General,
        Pane::Profiles,
        Pane::Tabs,
        Pane::Appearance,
        Pane::Automations,
        Pane::Plugins,
        Pane::Shortcuts,
        Pane::Advanced,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Pane::General => "General",
            Pane::Profiles => "Profiles",
            Pane::Tabs => "Tabs",
            Pane::Appearance => "Appearance",
            Pane::Automations => "Automations",
            Pane::Plugins => "Plugins",
            Pane::Shortcuts => "Shortcuts",
            Pane::Advanced => "Advanced",
        }
    }

    pub fn label(self) -> &'static str {
        crate::i18n::t(self.title())
    }

    pub const fn symbol(self) -> &'static str {
        match self {
            Pane::General => "gearshape.fill",
            Pane::Profiles => "person.2.fill",
            Pane::Tabs => "square.on.square.fill",
            Pane::Appearance => "circle.lefthalf.filled",
            Pane::Automations => "wand.and.rays",
            Pane::Plugins => "puzzlepiece.fill",
            Pane::Shortcuts => "keyboard.fill",
            Pane::Advanced => "slider.horizontal.3",
        }
    }

    pub const fn icon(self) -> Icon {
        match self {
            Pane::General => Icon::Gear,
            Pane::Profiles => Icon::PersonPair,
            Pane::Tabs => Icon::Tabs,
            Pane::Appearance => Icon::HalfCircle,
            Pane::Automations => Icon::Wand,
            Pane::Plugins => Icon::Puzzle,
            Pane::Shortcuts => Icon::Keyboard,
            Pane::Advanced => Icon::Sliders,
        }
    }

    pub fn index(self) -> usize {
        Pane::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Url(&'static str),
    ProfileUrl(&'static str),
    Utility(UtilityWindowKind),
    Command(&'static str),
    DeleteProfile,
}

mod custom;
pub use custom::Custom;

pub type Options = &'static [(&'static str, &'static str)];
pub type Cards = &'static [(&'static str, &'static str, &'static str)];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Toggle(&'static str),
    Popup(&'static str, Options),
    Segmented(&'static str, Options),
    Cards(&'static str, Cards),
    Checklist(Options),
    Button(&'static str, Act),
    Link(Act),
    Note,
    Custom(Custom),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Always,
    Unavailable,
    MacOnly,
    Sidebar,
    TopTabs,
    GlassAvailable,
    Glass,
    Outlines,
    StandardLayout,
    SidebarAddress,
    ToolbarAddress,
    CentredCommandBar,
    Minimalism,
    Framed,
    NewTabPage,
    RecentTabs,
    NeverCleansUp,
    NotDefaultBrowser,
    LoginItems,
    SharedDownloads,
    SeparateDownloads,
    KeptSites,
    MemorySaver,
    CalendarSource,
    Calendar,
    TabHoverMenu,
    AppIcons,
    WindowButtons,
    SyncOn,
    ExtensionSearch,
    WebKitOffered,
    AutomaticEngine,
    WebKitInUse,
    Updater,
    OfficialPlugins,
    OfficialCli,
    NoOfficialCli,
    OfficialAi,
    GlobalShortcut,
    Haptics,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct System {
    pub default_browser: Option<bool>,
    pub login_items: bool,
    pub calendar_source: bool,
    pub calendar: bool,
    pub app_icons: bool,
    pub sync_on: bool,
    pub webkit: bool,
    pub updater: bool,
    pub official_plugins: bool,
    pub official_cli: bool,
    pub official_cli_installed: bool,
    pub official_ai: bool,
    pub input: InputCapabilities,
    pub top_tabs: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub id: &'static str,
    pub pane: Pane,
    pub section: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub explained: bool,
    pub keywords: &'static str,
    pub control: Control,
    pub when: When,
    pub needs: &'static str,
}

impl Row {
    pub fn inside_sync_section(&self) -> bool {
        matches!(self.control, Control::Custom(Custom::SyncSectionPart))
    }

    pub fn standalone(&self) -> bool {
        matches!(
            self.control,
            Control::Cards(..)
                | Control::Custom(
                    Custom::SyncSection
                        | Custom::ProfileBar
                        | Custom::ProfileColour
                        | Custom::Containers
                        | Custom::TabIndicator
                        | Custom::TabLayout
                        | Custom::AfterClosing
                        | Custom::TabStripMode
                        | Custom::CommandBarPlacement
                        | Custom::ShortcutList
                        | Custom::PluginList
                        | Custom::AppIcon
                )
        )
    }

    pub fn shown(&self, settings: &Settings) -> bool {
        self.shown_in(settings, &System::default())
    }

    pub fn available_in(&self, system: &System) -> bool {
        match self.when {
            When::Unavailable => false,
            When::MacOnly => ardia_state::platform::Platform::current().is_mac(),
            When::GlassAvailable | When::Glass => crate::look::liquid_glass_available(),
            When::WebKitOffered | When::AutomaticEngine | When::WebKitInUse => system.webkit,
            When::NotDefaultBrowser => system.default_browser.is_some(),
            When::LoginItems => system.login_items,
            When::CalendarSource | When::Calendar => system.calendar_source,
            When::AppIcons => system.app_icons,
            When::WindowButtons => crate::window::caption_buttons::style_choosable(
                crate::window::caption_buttons::platform(),
            ),
            When::Updater => system.updater,
            When::OfficialPlugins => system.official_plugins,
            When::OfficialCli => system.official_cli,
            When::NoOfficialCli => !system.official_cli_installed,
            When::OfficialAi => system.official_ai,
            When::GlobalShortcut => system.input.global_shortcut,
            When::Haptics => system.input.haptics,
            When::Always
            | When::Sidebar
            | When::TopTabs
            | When::Outlines
            | When::SidebarAddress
            | When::StandardLayout
            | When::ToolbarAddress
            | When::CentredCommandBar
            | When::Minimalism
            | When::Framed
            | When::NewTabPage
            | When::RecentTabs
            | When::NeverCleansUp
            | When::SharedDownloads
            | When::SeparateDownloads
            | When::KeptSites
            | When::MemorySaver
            | When::TabHoverMenu
            | When::SyncOn
            | When::ExtensionSearch => true,
        }
    }

    pub fn shown_in(&self, settings: &Settings, system: &System) -> bool {
        self.available_in(system) && self.turned_on_by(settings, system)
    }

    pub fn searchable_in(&self, settings: &Settings, system: &System) -> bool {
        self.available_in(system) && (self.turned_on_by(settings, system) || !self.needs.is_empty())
    }

    fn turned_on_by(&self, settings: &Settings, system: &System) -> bool {
        use ardia_state::model::TabLayout;
        use ardia_state::settings::{
            AddressBar, CommandBarPlacement, EngineMode, InterfaceStyle, NewTabOpens,
            TabSwitcherOrder,
        };
        let top = system
            .top_tabs
            .unwrap_or(settings.tab_layout == TabLayout::Top);
        match self.when {
            When::Always
            | When::Unavailable
            | When::MacOnly
            | When::GlassAvailable
            | When::WebKitOffered
            | When::LoginItems
            | When::CalendarSource
            | When::AppIcons
            | When::WindowButtons
            | When::Updater
            | When::OfficialPlugins
            | When::OfficialCli
            | When::NoOfficialCli
            | When::OfficialAi
            | When::GlobalShortcut
            | When::Haptics => true,
            When::Sidebar => !top,
            When::TopTabs => top,
            When::Glass => settings.interface_style == InterfaceStyle::Glass,
            When::Outlines => settings.element_outlines,
            When::SidebarAddress => !top && !settings.minimalism_mode,
            When::StandardLayout => !settings.minimalism_mode,
            When::ToolbarAddress => {
                !settings.minimalism_mode && (top || settings.address_bar == AddressBar::Toolbar)
            }
            When::CentredCommandBar => {
                !settings.minimalism_mode
                    && settings.command_bar_placement != CommandBarPlacement::Field
            }
            When::Minimalism => settings.minimalism_mode,
            When::Framed => !settings.minimalism_mode && !settings.borderless_mode,
            When::NewTabPage => {
                settings.new_tab_opens == NewTabOpens::Page && !settings.minimalism_mode
            }
            When::RecentTabs => settings.tab_switcher_order == TabSwitcherOrder::Recent,
            When::NeverCleansUp => settings.clean_up_inactive_tabs_after_minutes.is_none(),
            When::NotDefaultBrowser => system.default_browser == Some(false),
            When::SharedDownloads => !settings.separate_download_folders,
            When::KeptSites => settings.memory_saver || settings.busy_tab_warnings,
            When::MemorySaver => settings.memory_saver,
            When::ExtensionSearch => settings
                .extension_search_engines
                .iter()
                .any(|e| e.is_default),
            When::SeparateDownloads => settings.separate_download_folders,
            When::Calendar => system.calendar,
            When::TabHoverMenu => settings.show_tab_hover_menu,
            When::SyncOn => system.sync_on,
            When::AutomaticEngine => settings.engine_mode == EngineMode::Automatic,
            When::WebKitInUse => settings.engine_mode != EngineMode::Chromium,
        }
    }
}

use super::platform_rows::{ADDRESS_BAR_ACTION, AUTO_UPDATE_EXPLAINS, MAC_ONLY};
pub use super::platform_rows::{
    APP_ICON_PLACES, AUTO_UPDATE_TITLE, InputCapabilities, keys_for, shown_keys,
};

const fn row(
    id: &'static str,
    pane: Pane,
    section: &'static str,
    title: &'static str,
    control: Control,
) -> Row {
    Row {
        id,
        pane,
        section,
        title,
        description: "",
        explained: false,
        keywords: "",
        control,
        when: When::Always,
        needs: "",
    }
}

impl Row {
    const fn says(mut self, description: &'static str) -> Self {
        self.description = description;
        self
    }

    const fn explains(mut self, description: &'static str) -> Self {
        self.description = description;
        self.explained = true;
        self
    }

    const fn keys(mut self, keywords: &'static str) -> Self {
        self.keywords = keywords;
        self
    }

    const fn when(mut self, when: When, needs: &'static str) -> Self {
        self.when = when;
        self.needs = needs;
        self
    }
}

use Control::{Button, Cards as CardChoice, Checklist, Link, Note, Popup, Segmented, Toggle};
use Custom as C;
use Pane::{Advanced, Appearance, Automations, General, Plugins, Profiles, Shortcuts, Tabs};

pub const CLI_PRIVATE_WINDOWS_LINE: &str = "A program can open a private window only it can see, which closes when it disconnects. It shares sign-ins with your other private windows.";

pub const CONTROL_PILL_LINE: &str =
    "While a program controls Ardia, a pill at the bottom of the page shows its icon and Stop.";
const NEEDS_SIDEBAR: &str = "Use vertical tabs to change this";
const NEEDS_CALENDAR: &str = "Allow calendar access to use this";
const NEEDS_AUTOMATIC: &str = "Set Engine to Automatic in General to use this";
const NEEDS_WEBKIT: &str = "Set Engine to Automatic or WebKit in General to use this";

pub const ASK_BEFORE: Options = &[
    ("warnBeforeQuitting", "Quitting with ⌘Q"),
    (
        "warnBeforeClosingWindow",
        "Closing a window with several tabs",
    ),
    (
        "warnBeforeClosingLastTab",
        "Closing the last tab in a profile",
    ),
    ("warnBeforeClosingTabGroup", "Closing a tab group"),
    (
        "warnBeforeMovingTabsToProfile",
        "Moving tabs to another profile",
    ),
];
pub const WINDOWS_AND_TABS: Options = &[
    ("keep", "Keep windows and tabs"),
    ("unloaded", "Keep tabs unloaded"),
    ("close", "Start fresh"),
];

pub const fn on_launch_value(launch: OnLaunch) -> &'static str {
    match launch {
        OnLaunch::KeepWindowsAndTabs => "keep",
        OnLaunch::KeepTabsUnloaded => "unloaded",
        OnLaunch::StartFresh => "close",
    }
}

pub fn on_launch_from(value: &str) -> OnLaunch {
    match value {
        "unloaded" => OnLaunch::KeepTabsUnloaded,
        "close" => OnLaunch::StartFresh,
        _ => OnLaunch::KeepWindowsAndTabs,
    }
}
pub const SIDEBAR_SIDES: Options = &[("left", "Left"), ("right", "Right")];
pub const SLEEPING_LOOKS: Options = &[
    ("normal", "Look normal"),
    ("strike", "Dim title"),
    ("fade", "Fade icon and title"),
];
pub const NEW_TAB_OPENS: Options = &[("page", "New Tab page"), ("commandBar", "Command bar")];
pub const NEW_TABS_DOWN: Options = &[
    ("bottom", "At the bottom"),
    ("top", "At the top"),
    ("nextToCurrent", "Below the current tab"),
];
pub const NEW_TABS_ACROSS: Options = &[
    ("bottom", "On the right"),
    ("top", "On the left"),
    ("nextToCurrent", "Next to the current tab"),
];
pub const OTHER_SITE_LINKS: Options = &[("same", "Same tab"), ("peek", "Peek")];
const TAB_HOLD: Options = &[("group", "Group, then split view"), ("split", "Split view")];
const SLEEP_UNUSED: Options = &[
    ("never", "Never"),
    ("1h", "1 hour"),
    ("4h", "4 hours"),
    ("12h", "12 hours"),
    ("24h", "1 day"),
];
const NEW_TAB_LINKS: Options = &[
    ("tab", "New tab"),
    ("peek", "Peek"),
    ("littleArdia", "Little Ardia"),
];
const PEEK_BUTTONS: Options = &[
    ("top", "In the title bar"),
    ("left", "On the left"),
    ("right", "On the right"),
];
pub const CLEAN_UP: Options = &[
    ("never", "Never"),
    ("720", "12 hours"),
    ("1440", "24 hours"),
    ("10080", "7 days"),
    ("43200", "30 days"),
];
const MODES: Cards = &[
    ("auto", "Automatic", ""),
    ("light", "Light", ""),
    ("dark", "Dark", ""),
];
const STYLES: Cards = &[("glass", "Glass", ""), ("classic", "Classic", "")];
const GLOWS: Options = &[("full", "Full"), ("soft", "Soft"), ("off", "Off")];
const WINDOW_BUTTONS: Options = &[
    ("native", "Native"),
    ("trafficLights", "Traffic lights"),
    ("hidden", "From the desktop"),
];
const SELECTED_TOP_APP: Options = &[
    ("ring", "Ring"),
    ("fill", "Fill only"),
    ("outline", "Outline only"),
];
const SWITCHER_ORDERS: Cards = &[
    (
        "recent",
        "Recent tabs",
        "Most recently used first; let go to switch, like Arc and Dia.",
    ),
    ("inOrder", "In order", "Down the tab list, like Chrome."),
];
const SWITCHER_PROFILES: Options = &[("current", "Current profile"), ("all", "All profiles")];
const SWITCHER_VIEWS: Cards = &[
    ("thumbnails", "Page previews", "A row of page pictures."),
    (
        "compactList",
        "Compact list",
        "Titles and sites, one per line.",
    ),
    ("none", "None", "Switches without showing anything."),
];
pub const AFTER_CLOSING_DOWN: Cards = &[
    ("tabAbove", "Tab above", "Goes to the tab right above it."),
    ("tabBelow", "Tab below", "Goes to the tab right below it."),
    (
        "previouslyActive",
        "Previously active tab",
        "Goes back to the tab you used before, like Arc.",
    ),
];
pub const AFTER_CLOSING_ACROSS: Cards = &[
    (
        "tabAbove",
        "Tab to the left",
        "Goes to the tab to the left.",
    ),
    (
        "tabBelow",
        "Tab to the right",
        "Goes to the tab to the right.",
    ),
    (
        "previouslyActive",
        "Previously active tab",
        "Goes back to the tab you used before, like Arc.",
    ),
];
const ADDRESS_BAR: Cards = &[
    (
        "toolbar",
        "In the toolbar",
        "Above the page, with its buttons.",
    ),
    (
        "sidebar",
        "In the sidebar",
        "Above your tabs; the page gets more room.",
    ),
];
pub const COMMAND_BAR_PLACES: Cards = &[
    (
        "field",
        "At the address",
        "Opens where the address is, like Chrome.",
    ),
    (
        "centred",
        "In the center",
        "Floats over the page, like Arc.",
    ),
];
const ADDRESS_BAR_BUTTONS: Options = &[("hover", "Show on hover"), ("always", "Always show")];
const MINIMALISM_PINNED_ICONS: Options = &[("letters", "Letters"), ("logos", "Site Logos")];
pub const BOOKMARKS_BAR: Options = &[
    ("always", "Always"),
    ("newTab", "On new tabs"),
    ("never", "Never"),
    ("hidden", "Hide bookmarks entirely"),
];
pub const FULL_SCREEN_FRAME: Options = &[
    ("keep", "Keep frame"),
    ("remove", "Remove"),
    ("tabsHidden", "Remove when tabs are hidden"),
];
const PEEK_WITH: Options = &[("shift", "⇧-click"), ("alt", "⌥-click"), ("off", "Off")];
const SPLIT_WITH: Options = &[("altShift", "⌥⇧-click"), ("alt", "⌥-click")];
pub const MEMORY_SAVER: &[(&str, &str, &str)] = &[
    ("off", "Off", "Tabs stay loaded."),
    (
        "moderate",
        "Moderate",
        "Sleeps tabs slowly and unloads idle profiles after 1h.",
    ),
    (
        "balanced",
        "Balanced (recommended)",
        "Sleeps idle tabs automatically and unloads idle profiles after 15m.",
    ),
    (
        "maximum",
        "Maximum",
        "Sleeps tabs aggressively and unloads idle profiles after 5m.",
    ),
];
pub const BATTERY_SAVER: &[(&str, &str, &str)] = &[
    (
        "lowBattery",
        "When battery is low",
        "Pauses busy background tabs at 20% battery or in Low Power Mode.",
    ),
    (
        "unplugged",
        "When unplugged",
        "Pauses busy background tabs on battery or in Low Power Mode.",
    ),
    (
        "never",
        "Never",
        "Background tabs and animations always run at full speed.",
    ),
];
pub const LANGUAGES: Options = &[
    ("system", "System default"),
    ("en", "English"),
    ("zh-Hans", "简体中文"),
];
const SUGGEST: Options = &[
    ("searchSuggestions", "Searches"),
    ("commandBarHistory", "Pages from history"),
];

pub const ROWS: &[Row] = &[
    row("general.defaultBrowser", General, "Default browser", "Default browser", Button("Set Ardia as Default", Act::Command("settings:makeDefaultBrowser")))
        .says("Make Ardia your default browser.")
        .keys("default set as default links")
        .when(When::NotDefaultBrowser, ""),
    row("general.language", General, "Language", "Language", Popup("language", LANGUAGES))
        .says("Used for Ardia's menus, settings and sidebar.")
        .keys("language locale interface translate translation chinese simplified english system 语言 中文 简体 英文"),
    row("general.openAtLogin", General, "Startup and quitting", "Open Ardia at login", Control::Custom(C::OpenAtLogin))
        .keys("startup launch login items boot")
        .when(When::LoginItems, ""),
    row("general.windowsAndTabs", General, "Startup and quitting", "When Ardia quits", Control::Custom(C::RestoreSession))
        .says("What you see the next time you open it. Keep tabs unloaded opens a new tab and loads the others only when you click them. Closed windows stay in History › Recently Closed.")
        .keys("restore session reopen preserve tabs start fresh windows and tabs launch startup keep tabs unloaded asleep sleeping"),
    row("general.askBefore", General, "Startup and quitting", "Ask before", Checklist(ASK_BEFORE))
        .says("Ardia asks before doing any of these.")
        .keys("quit confirm cmd q last window exit warn before quitting close window warn before closing a window with multiple tabs close tab warn before closing last tab in a profile close group folder accidentally warn before closing a tab group warn before moving tabs between profiles warn last tab move tab"),
    row("general.engineMode", General, "Web engine", "Engine", Control::Custom(C::EngineMode))
        .keys("engine mode only just chromium only webkit only safari automatic always webkit limitations limitations not supported unsupported passkeys security keys picture in picture client hints midi casting chromecast chrome.debugger webrequest removeparam about engines how automatic works")
        .when(When::WebKitOffered, ""),
    row("general.searchControlled", General, "Search", "An extension is controlling this setting", Control::Custom(C::SearchControlled))
        .says("To change your default search engine, disable the extension or manage its settings.")
        .when(When::ExtensionSearch, ""),
    row("general.searchEngine", General, "Search", "Search engine", Control::Custom(C::SearchEngine))
        .says("All profiles use these search settings.")
        .keys("google duckduckgo bing kagi ecosia default search engine command bar new tab page"),
    row("general.siteSearch", General, "Search", "Site search", Link(Act::Command(crate::settings::subpages::OPEN_SITE_SEARCH)))
        .says("Type a site or shortcut and press Tab to search it directly.")
        .keys("site search tab to search shortcut custom site keyword host brand color"),
    row("general.otherEngines", General, "Search", "Other search engines", Link(Act::Command(crate::settings::subpages::OPEN_OTHER_ENGINES)))
        .says("Additional search engines you can set as default or search with a shortcut.")
        .keys("custom search site search keyword"),
    row("general.suggestWhileTyping", General, "Search", "Suggest while typing", Checklist(SUGGEST))
        .says("Searches and pages from your history.")
        .keys("autocomplete show search suggestions history visited pages browsing history command bar omnibox search suggestions history suggestions"),
    row("general.showSelectionSearch", General, "Search", "Search button on selected text", Toggle("showSelectionSearch"))
        .says("Shows a Search button over text you select.")
        .keys("selection selected text popover popup highlight show search button when selecting text"),
    row("general.downloadsFolder", General, "Downloads", "Downloads folder", Control::Custom(C::DownloadsFolder))
        .says("Where downloaded files are saved.")
        .keys("download location save to path folder")
        .when(When::SharedDownloads, "Turn off Separate folder for each profile to set one folder here"),
    row("general.separateDownloadFolders", General, "Downloads", "Separate folder for each profile", Control::Custom(C::SeparateDownloads))
        .says("Each profile saves to its own folder.")
        .keys("all profiles global download location use these settings for every profile per profile"),
    row("general.askWhereToSave", General, "Downloads", "Ask where to save each file", Control::Custom(C::AskWhereToSave))
        .keys("download location save as prompt choose folder"),
    row("general.blockAds", General, "Content blocking", "Block ads", Control::Custom(C::BlockCategory))
        .keys("ad blocker adblock ublock origin easylist"),
    row("general.blockTrackers", General, "Content blocking", "Block trackers", Control::Custom(C::BlockCategory))
        .keys("tracking easyprivacy fingerprinting"),
    row("general.blockCookieBanners", General, "Content blocking", "Block cookie banners", Control::Custom(C::BlockCategory))
        .keys("cookies consent gdpr popups"),
    row("general.filterLists", General, "Content blocking", "Filters and exceptions", Link(Act::Command(crate::settings::general_subpages::OPEN_FILTER_LISTS)))
        .says("Extra filter lists for the blocker.")
        .keys("filter lists annoyances malware regional ad block settings custom filter list allowlist exceptions hidden elements"),
    row("general.sync", General, "Sync", "Sync", Control::Custom(C::SyncSection))
        .explains("Keep your profiles, tabs and settings the same on every Mac.")
        .keys("icloud drive recovery phrase devices turn on sync end to end encrypted sync folder dropbox what syncs unpinned tabs open tabs data types computers macs remove device"),
    row("general.syncFolder", General, "Sync", "Sync folder", Control::Custom(C::SyncSectionPart))
        .keys("icloud drive dropbox folder")
        .when(When::SyncOn, "Turn on Sync to use this"),
    row("general.whatSyncs", General, "Sync", "What syncs", Control::Custom(C::SyncSectionPart))
        .says("What to sync.")
        .keys("unpinned tabs regular tabs today tabs arc spaces tabs on every mac same tabs continue on another mac sync all open tabs open tabs data types")
        .when(When::SyncOn, "Turn on Sync to use this"),
    row("general.syncDevices", General, "Sync", "Devices", Control::Custom(C::SyncSectionPart))
        .says("Computers syncing with this one.")
        .keys("devices computers macs remove device")
        .when(When::SyncOn, "Turn on Sync to use this"),
    row("general.autoUpdate", General, "Updates", AUTO_UPDATE_TITLE, Control::Custom(C::AutoUpdate))
        .explains(AUTO_UPDATE_EXPLAINS)
        .keys("update install sparkle check for updates automatically automatic updates")
        .when(When::Updater, ""),
    row("general.updateChannel", General, "Updates", "Update channel", Control::Custom(C::UpdateChannel))
        .says("Nightly gets fixes first.")
        .keys("nightly stable beta")
        .when(When::Updater, ""),
    row("general.version", General, "Updates", "Version", Control::Custom(C::Version))
        .keys("version update about check for updates now engine chromium license"),
    row("general.shareDiagnostics", General, "Privacy", crate::settings::data::SHARING_TOGGLE, Control::Custom(C::ShareDiagnostics))
        .keys("telemetry analytics diagnostics crash share anonymous crash reports and usage stats"),
    row("general.crashDetails", General, "Privacy", "What's sent", Link(Act::Command(crate::settings::general_subpages::OPEN_CRASH_DETAILS)))
        .says("What's sent and what's kept on this computer.")
        .keys("telemetry data collection analytics usage data what's sent"),
    row("general.importBrowser", General, "Import", "Import from another browser", Button("Import…", Act::Utility(UtilityWindowKind::Import)))
        .says("From Chrome, Arc, Safari, Firefox and more.")
        .keys("migrate switch transfer import from another browser setup code demo preset arc layout"),
    row("general.redoSetup", General, "Import", "Set up Ardia again", Button("Redo Setup…", Act::Utility(UtilityWindowKind::Onboarding)))
        .says("Run setup again, starting from your current settings.")
        .keys("onboarding setup redo welcome start over walkthrough first run"),
    row("profiles.profiles", Profiles, "Profiles", "Profiles", Control::Custom(C::ProfileBar))
        .says("Pick one to edit it; drag to reorder. ⌃1–⌃9 switch.")
        .keys("create profile new profile delete profile reorder work personal drag switch profiles profile settings"),
    row("profiles.name", Profiles, "This profile", "Name", Control::Custom(C::ProfileName))
        .keys("profile name rename"),
    row("profiles.icon", Profiles, "This profile", "Icon", Control::Custom(C::ProfileIcon))
        .keys("profile icon emoji symbol"),
    row("profiles.syncThisProfile", Profiles, "This profile", "Sync this profile", Control::Custom(C::ProfileSync))
        .keys("sync profile sync")
        .when(When::SyncOn, "Turn on Sync to use this"),
    row("profiles.profileDownloadsFolder", Profiles, "This profile", "Downloads folder", Control::Custom(C::ProfileDownloadsFolder))
        .keys("download location save to folder")
        .when(When::SeparateDownloads, "Turn on Separate folder for each profile in General"),
    row("profiles.preloadPages", Profiles, "This profile", "Preload pages", Control::Custom(C::ProfileFlag(Flag::PreloadPages)))
        .explains("Links open faster, but pages you may never visit are fetched too.")
        .keys("preload prerender preconnect prefetch speed faster"),
    row("profiles.siteSettings", Profiles, "This profile", "Site settings", Link(Act::Command(crate::settings::subpages::OPEN_SITES)))
        .says("Permissions, autoplay, notifications and zoom.")
        .keys("camera microphone location popups cookies javascript clear site data website settings site permissions autoplay notifications zoom levels permissions"),
    row("profiles.themeColor", Profiles, "This profile", "Color", Control::Custom(C::ProfileColour))
        .says("Pick a theme color and edit it: colors, intensity, blur, noise and direction.")
        .keys("theme theme colour theme color color gradient custom theme custom colour edit theme reset theme intensity pass-through blur noise grain direction tint"),
    row("profiles.containers", Profiles, "Containers", "Containers", Control::Custom(C::Containers))
        .explains("Containers keep site data separate within this profile. Tabs in a container share its cookies and sign-ins.")
        .keys("container containers isolated site data separate cookies sign-ins accounts banking shopping work personal"),
    row("profiles.containerIndicator", Profiles, "Containers", "Tab indicator", Control::Custom(C::TabIndicator))
        .says("How a tab shows which container it belongs to.")
        .keys("tab indicator container indicator tint lines glossy container color isolated site data"),
    row("profiles.passwordManager", Profiles, "Passwords and autofill", "Password manager", Control::Custom(C::PasswordManager))
        .says("Ardia's own, a plugin, or none for an extension.")
        .keys("password manager passwords app passkeys verification codes"),
    row("profiles.offerToSavePasswords", Profiles, "Passwords and autofill", "Save and fill passwords", Control::Custom(C::ProfileFlag(Flag::PasswordsOffered)))
        .says("Offers to save logins and fills saved ones.")
        .keys("password manager logins credentials keychain"),
    row("profiles.passwords", Profiles, "Passwords and autofill", "Saved passwords", Link(Act::Command(crate::settings::subpages::OPEN_PASSWORDS)))
        .says("Saved passwords, import and export.")
        .keys("csv logins import passwords backup export passwords saved passwords never saved 1password bitwarden password manager"),
    row("profiles.addresses", Profiles, "Passwords and autofill", "Save and fill addresses", Control::Custom(C::ProfileFlag(Flag::AddressesAutofilled)))
        .says("Names, addresses, email addresses and phone numbers.")
        .keys("forms contact phone email add address addresses"),
    row("profiles.savedAddresses", Profiles, "Passwords and autofill", "Saved addresses", Link(Act::Command(crate::settings::subpages::OPEN_ADDRESSES)))
        .says("Names, addresses, email addresses and phone numbers.")
        .keys("edit address add address contact phone email autofill"),
    row("profiles.cards", Profiles, "Passwords and autofill", "Save and fill cards", Control::Custom(C::ProfileFlag(Flag::CardsAutofilled)))
        .says("Verify your identity to show a saved card number.")
        .keys("payment debit card forms save and fill credit cards credit cards"),
    row("profiles.savedCards", Profiles, "Passwords and autofill", "Saved cards", Link(Act::Command(crate::settings::subpages::OPEN_CARDS)))
        .keys("edit card add card payment credit card debit card autofill"),
    row("profiles.extensions", Profiles, "Extensions", "Installed extensions", Control::Custom(C::InstalledExtensions))
        .says("From the Chrome Web Store. Each profile has its own.")
        .keys("add ons plugins installed extensions install extension url add from a link developer mode load unpacked extension"),
    row("profiles.webStore", Profiles, "Extensions", "Get extensions", Button("Open Web Store", Act::ProfileUrl("https://chromewebstore.google.com")))
        .says("Add to Ardia installs into this profile.")
        .keys("install extension chrome web store"),
    row("profiles.exportBookmarks", Profiles, "Data", "Export bookmarks", Control::Custom(C::ExportBookmarks))
        .says("As an HTML file any browser can import.")
        .keys("backup html netscape bookmarks.html save bookmarks transfer"),
    row("profiles.clearBrowsingData", Profiles, "Data", "Clear browsing data", Button("Clear…", Act::Command("clearBrowsingData")))
        .explains("History, cookies, site data and cached files for this profile.")
        .keys("clear history cookies cache delete data"),
    row("profiles.deleteProfile", Profiles, "Data", "Delete profile", Button("Delete…", Act::DeleteProfile))
        .explains("Removes its tabs, history, bookmarks and site data."),
    row("profiles.defaultProfile", Profiles, "All profiles", "Default profile", Control::Custom(C::DefaultProfile))
        .says("Used for new windows.")
        .keys("new window"),
    row("profiles.showProfileDots", Profiles, "All profiles", "Show the profile switcher in the sidebar", Toggle("showProfileDots"))
        .says("A dot for each profile, or its icon if you gave it one.")
        .keys("dots pager profile switcher page dots sidebar footer hide show profile dots spaces space icons profile dots switcher emoji symbol arc profile icons"),
    row("profiles.mouseButtonsSwitchProfiles", Profiles, "All profiles", "Switch profiles with the mouse's back and forward buttons", Toggle("mouseButtonsSwitchProfiles"))
        .explains("Over the sidebar. Over the page they still go back and forward.")
        .keys("mouse mouse buttons side buttons back button forward button button 4 button 5 thumb buttons next profile previous profile spaces switch spaces arc logitech mx master"),
    row("profiles.shareTopApps", Profiles, "All profiles", "Share Top Apps", Note)
        .keys("pinned tabs favorites essentials spaces shared"),
    row("profiles.spacesFollowAppearance", Profiles, "All profiles", "Use Ardia’s light or dark mode in every profile", Toggle("spacesFollowAppearance"))
        .says("Every profile follows this, whatever its theme says.")
        .keys("space profile theme arc theme follow system profile themes follow this appearance"),
    row("tabs.layout", Tabs, "Layout", "Tab layout", Control::Custom(C::TabLayout))
        .says("In the sidebar or across the top.")
        .keys("vertical tabs horizontal tabs top tabs sidebar"),
    row("tabs.autoHideTabs", Tabs, "Layout", "Auto-hide tabs", Toggle("autoHideTabs"))
        .says("Tabs slide away until you point at the edge.")
        .keys("hide tabs hide sidebar show sidebar toggle sidebar sidebar shortcut cmd s hide tab bar tab strip top tabs focus mode full screen zen window edge slide"),
    row("tabs.sidebarSide", Tabs, "Layout", "Sidebar position", Segmented("sidebarSide", SIDEBAR_SIDES))
        .says("Left, like Dia, or right, like Arc.")
        .keys("right left side position flip mirror sidebar on the right right sidebar arc")
        .when(When::Sidebar, ""),
    row("tabs.buttons", Tabs, "Layout", "Show buttons", Control::Custom(C::Buttons))
        .says("Hide Tabs and Clear in the sidebar.")
        .keys("toggle sidebar sidebar button hide tabs button show the hide tabs button clear unpinned tabs close all tabs clear today divider arc show clear button clear button"),
    row("tabs.tabStripMode", Tabs, "Layout", "Tabs across the top", Control::Custom(C::TabStripMode))
        .says("Simple gives every tab one width and a count that opens the list. Genius adds tabs beside their source, folded sleeping tabs and the playing tab at the edge.")
        .keys("simple genius classic tab width tab strip horizontal tabs top tabs too many tabs scroll tabs tab count fold playing same width overflow")
        .when(When::TopTabs, ""),
    row("tabs.badges", Tabs, "Tabs and Top Apps", "Unread badges", Control::Custom(C::Badges))
        .says("Show unread counts on tabs and Top Apps.")
        .keys("unread badge badges bubble count notification notifications dot red gmail inbox messages arc show unread counts on tabs pinned tiles favorites indicators"),
    row("tabs.sleepingTabs", Tabs, "Tabs and Top Apps", "Sleeping and unloaded tabs", Control::Custom(C::SleepingTabs))
        .says("How tabs whose page isn't loaded look.")
        .keys("unloaded asleep sleeping discarded dim grey gray inactive fade icons of unloaded tabs strikethrough strike line through crossed out memory saver strike through sleeping tabs fade faded title fade titles"),
    row("tabs.pinnedTabsReopenAtPinnedUrl", Tabs, "Tabs and Top Apps", "Reopen closed pinned tabs at their pinned URL", Toggle("pinnedTabsReopenAtPinnedUrl"))
        .says("Off, a pinned tab you close comes back on the last page it showed. A pinned tab's Customize menu changes it for that tab.")
        .keys("pinned pinned url home reset reopen closed close cmd w last page last visited remember restore original url top apps arc dia"),
    row("tabs.closedTopAppTiles", Tabs, "Tabs and Top Apps", "Draw tiles for closed Top Apps", Toggle("closedTopAppTiles"))
        .says("Off, Top Apps that aren't open show a faded icon.")
        .keys("pinned tiles favorites top apps tile tiles background closed open unloaded faded contrast"),
    row("tabs.balancedTopApps", Tabs, "Tabs and Top Apps", "Grow Top Apps as the sidebar widens", Toggle("balancedTopApps"))
        .says("Up to four per row, sized to the sidebar, like Arc.")
        .keys("pinned tiles favorites grid columns rows arc")
        .when(When::Sidebar, ""),
    row("tabs.topAppFolders", Tabs, "Tabs and Top Apps", "Make folders in Top Apps", Toggle("topAppFolders"))
        .says("Hold one Top App over another to make a folder.")
        .keys("folder folders top apps pinned tiles favorites group tile folder stack"),
    row("tabs.tabHold", Tabs, "Tabs and Top Apps", "Holding a tab over another tab", Popup("tabHold", TAB_HOLD))
        .says("Hold a dragged tab on another tab for a moment.")
        .keys("hold hover long hover rest drag drop group tab group make a group split split view side by side"),
    row("tabs.tabReorderHaptics", Tabs, "Tabs and Top Apps", "Haptic feedback when reordering tabs", Toggle("tabReorderHaptics"))
        .says("The trackpad ticks as a dragged tab moves to a new place or over another window.")
        .keys("haptic haptics trackpad force touch tick vibration feedback drag reorder move tabs")
        .when(When::Haptics, ""),
    row("tabs.swipeBetweenTabs", Tabs, "Tabs and Top Apps", "Swipe between tabs", Toggle("swipeBetweenTabs"))
        .says("Swipe with two fingers on the address bar to change tabs.")
        .keys("swipe gesture trackpad two fingers next tab previous tab toolbar address bar scroll left right"),
    row("tabs.showTabHoverMenu", Tabs, "Tabs and Top Apps", "Show tab hover menu", Toggle("showTabHoverMenu"))
        .says("Rest on a tab to see its address and quick actions.")
        .keys("hover hover card popup pop-up tooltip tab actions reset distracting dia"),
    row("tabs.showFullUrlInTabHoverMenu", Tabs, "Tabs and Top Apps", "Show full address in tab hover menu", Toggle("showFullUrlInTabHoverMenu"))
        .says("Off, it shows only the domain.")
        .keys("hover hover card popup url address link domain full url path")
        .when(When::TabHoverMenu, "Turn on Show tab hover menu to use this"),
    row("tabs.autoPictureInPicture", Tabs, "Media", "Automatic Picture in Picture", Toggle("autoPictureInPicture"))
        .says("Videos and calls pop out when you switch tabs or leave the window.")
        .keys("pip video floating mini player"),
    row("tabs.pipClosePausesVideo", Tabs, "Media", "Close button pauses Picture in Picture video", Toggle("pipClosePausesVideo"))
        .says("The close button on a floating video also pauses it. Back to Tab keeps it playing.")
        .keys("pip picture in picture close button x stop pause playing background mini player arc"),
    row("tabs.playingNowAcrossProfiles", Tabs, "Media", "Keep Playing now across profiles", Toggle("playingNowAcrossProfiles"))
        .says("Media playing in one profile shows in every profile's sidebar.")
        .keys("playing now now playing media card media controls sidebar player music spotify youtube spaces every profile"),
    row("tabs.videoUpscaling", Tabs, "Media", "Video upscaling", Toggle("videoUpscaling"))
        .says("Sharpens low-resolution video in the tab you're watching, on Apple silicon.")
        .keys("super resolution sharpen video quality")
        .when(When::MacOnly, ""),
    row("tabs.pipCaptions", Tabs, "Picture in Picture captions", "Preview", Control::Custom(C::CaptionPreview))
        .keys("pip captions subtitles closed captions preview reset defaults")
        .when(When::MacOnly, ""),
    row("tabs.pipCaptionSize", Tabs, "Picture in Picture captions", "Text size", Control::Custom(C::CaptionSize))
        .keys("pip captions subtitles closed captions font size scale")
        .when(When::MacOnly, ""),
    row("tabs.pipCaptionOpacity", Tabs, "Picture in Picture captions", "Background opacity", Control::Custom(C::CaptionOpacity))
        .keys("pip captions subtitles closed captions transparency background")
        .when(When::MacOnly, ""),
    row("tabs.pipCaptionWeight", Tabs, "Picture in Picture captions", "Text weight", Segmented("pipCaptionWeight", &[("regular", "Regular"), ("medium", "Medium"), ("bold", "Bold")]))
        .keys("pip captions subtitles closed captions font weight bold")
        .when(When::MacOnly, ""),
    row("tabs.pipCaptionPosition", Tabs, "Picture in Picture captions", "Position", Segmented("pipCaptionPosition", &[("top", "Top"), ("bottom", "Bottom")]))
        .keys("pip captions subtitles closed captions placement top bottom")
        .when(When::MacOnly, ""),
    row("tabs.pipCaptionLines", Tabs, "Picture in Picture captions", "Maximum lines", Control::Custom(C::CaptionLines))
        .keys("pip captions subtitles closed captions line limit")
        .when(When::MacOnly, ""),
    row("tabs.newTabOpens", Tabs, "New tabs", "New tab opens", Control::Custom(C::NewTabOpens))
        .says("Command Bar opens over the page when you press ⌘T, like Arc.")
        .keys("new tab page command bar cmd t"),
    row("tabs.newTabUrl", Tabs, "New tabs", "Custom address", Control::Custom(C::NewTabUrl))
        .says("A page to open instead of the New Tab page: a web address or an extension's page. Leave empty for the default, or for the page a New Tab extension sets.")
        .keys("custom new tab new tab url home page homepage start page custom url cmd t new tab page address extension chrome-extension speed dial")
        .when(When::NewTabPage, "Set New tab opens to New Tab page"),
    row("tabs.newTabPosition", Tabs, "New tabs", "Add new tabs", Control::Custom(C::NewTabPosition))
        .says("Where ⌘T puts the new tab.")
        .keys("new tab position next to current tab after current tab beside right of below adjacent end left top bottom order cmd t new tab button plus position"),
    row("tabs.showTabMenuButton", Tabs, "New tabs", "Show tab menu button", Toggle("showTabMenuButton"))
        .says("Use the chevron next to New Tab to see open tabs and reopen closed ones.")
        .keys("overflow menu hide chevron new tab arrow"),
    row("tabs.shareTabsAcrossWindows", Tabs, "New tabs", "Share tabs across windows", Toggle("shareTabsAcrossWindows"))
        .says("Every window shows the same tabs, like Arc.")
        .keys("arc multiple windows same tabs sync windows shared sidebar unpinned"),
    row("tabs.ctrlTab", Tabs, "Switching tabs", "⌃Tab goes to", CardChoice("tabSwitcherOrder", SWITCHER_ORDERS))
        .says("Your most recent tabs first, or the next tab down the list.")
        .keys("ctrl tab control tab alt tab tab switcher switch tabs switching tabs recent tabs recently used last tab previous tab next tab cycle tabs mru in order order tabbing arc dia chrome"),
    row("tabs.tabSwitcherProfiles", Tabs, "Switching tabs", "Recent tabs come from", Popup("tabSwitcherProfiles", SWITCHER_PROFILES))
        .says("Only this profile's tabs, or tabs from every profile in this window.")
        .keys("ctrl tab control tab tab switcher recent tabs recently used across profiles every profile all profiles current profile other profiles spaces mru")
        .when(When::RecentTabs, "Choose Recent tabs to use this"),
    row("tabs.tabSwitcherView", Tabs, "Switching tabs", "Tab switcher shows", CardChoice("tabSwitcherView", SWITCHER_VIEWS))
        .says("Page previews, a compact list of titles, or nothing at all while you switch.")
        .keys("tab switcher switcher compact list list thumbnails previews page previews pictures overlay hud none ctrl tab control tab"),
    row("tabs.slidingTabHighlight", Tabs, "Switching tabs", "Slide the selected tab highlight", Toggle("slidingTabHighlight"))
        .keys("sliding tab indicator selected active tab animation motion glide move highlight"),
    row("tabs.afterClosingTab", Tabs, "Switching tabs", "After closing a tab", Control::Custom(C::AfterClosing))
        .says("Go back to the previously active tab, or to the tab above or below (to the left or right across the top).")
        .keys("close tab closing closing tab closing a tab tab closing tab close after closing after close close behavior close behaviour cmd w next tab previous tab tab above tab to the left tab below tab to the right neighbour neighbor adjacent adjacent tab last used previously active focus select activate mru arc chrome firefox"),
    row("tabs.openLinksInLittleArdia", Tabs, "Links", "Open links from other apps in Little Ardia", Control::Custom(C::LinksInLittleArdia))
        .says("⌘O moves the page to Ardia. Closing the window discards it.")
        .keys("little ardia little arc arc little window small window mini window external links links from other apps open links discord slack mail messages"),
    row("tabs.appLinksFirst", Tabs, "Links", "Put external links first when they open as tabs", Toggle("appLinksFirst"))
        .says("They go to the top, just below your pinned tabs.")
        .keys("external links other apps default browser top first left position"),
    row("tabs.openLinksInApps", Tabs, "Links", "Open links in installed apps", Toggle("openLinksInApps"))
        .says("Links to a site you installed as an app open in that app.")
        .keys("installed app pwa web app open links target blank new tab external links site installed")
        .when(MAC_ONLY, ""),
    row("tabs.littleArdiaOpensNewTabLinks", Tabs, "Links", "Keep new-tab links inside a Little Ardia window", Toggle("littleArdiaOpensNewTabLinks"))
        .says("New-tab links load in place. ⌘-click still opens behind.")
        .keys("target blank new tab links inside little ardia load right there behind command click"),
    row("tabs.littleArdiaShortcutFromAnyApp", Tabs, "Links", "Shortcut opens Little Ardia from other apps", Toggle("littleArdiaShortcutFromAnyApp"))
        .says("Its shortcut works while another app is in front.")
        .keys("global shortcut global hotkey hotkey shortcut any app other apps system wide option command n new little ardia window in front")
        .when(When::GlobalShortcut, ""),
    row("tabs.peekLinksToOtherSites", Tabs, "Links", "Links to other sites open in", Control::Custom(C::PeekOtherSites))
        .explains("From Top Apps and pinned tabs.")
        .keys("peek preview external links other sites pinned pinned tabs top apps favorites glance arc zen gmail target blank"),
    row("tabs.newTabLinksOpenIn", Tabs, "Links", "Links that would open a new tab", Popup("newTabLinksOpenIn", NEW_TAB_LINKS))
        .says("When you click a link that would open a new tab.")
        .keys("peek new tab target blank links preview open links open new-tab links in"),
    row("tabs.popupsOpenAsTabs", Tabs, "Links", "Open pop-ups as tabs", Toggle("popupsOpenAsTabs"))
        .says("Pop-up windows from pages open as tabs instead.")
        .keys("popup pop-up pop up window.open new window outlook sign in oauth as tab links"),
    row("tabs.peekButtons", Tabs, "Links", "Show Peek buttons", Popup("peekButtons", PEEK_BUTTONS))
        .says("Close, Open as Tab and Split View, in the title bar or beside it.")
        .keys("peek buttons close expand split view left right side position arc zen glance open as tab title bar float beside"),
    row("tabs.cleanUp", Tabs, "Clean up", "Close unused tabs after", Control::Custom(C::CleanUp))
        .says("Closes tabs you haven't used in this long.")
        .keys("archive auto close inactive tabs duplicates custom minutes clean up tabs i haven't used in"),
    row("tabs.suggestCleanUp", Tabs, "Clean up", "Suggest a clean-up", Toggle("suggestCleanUp"))
        .says("Shows a card once 10 or more tabs go unused.")
        .keys("upsell tidy suggestion don't show again card inactive tabs suggest cleaning up when tabs pile up")
        .when(When::NeverCleansUp, "Set Close unused tabs after to Never"),
    row("tabs.tidyTabs", Tabs, "Clean up", "Tidy Tabs", Toggle("tidyTabs"))
        .explains("Groups tabs by site once you have more than six.")
        .keys("tidy broom organize tabs group by site clean up arc max")
        .when(When::Sidebar, ""),
    row("appearance.theme", Appearance, "Look", "Theme", CardChoice("appearance", MODES))
        .says("Incognito windows are always dark.")
        .keys("appearance dark mode light mode dark light automatic night system"),
    row("appearance.adaptiveDarkMode", Appearance, "Look", "Adaptive Dark Mode", Toggle("adaptiveDarkMode"))
        .explains("Darkens light sites when Ardia is dark. Sites with their own color preferences stay unchanged.")
        .keys("adaptive dark mode dark websites dark pages force dark dark reader night mode invert darken web content safari color scheme"),
    row("appearance.interfaceStyle", Appearance, "Look", "Interface style", CardChoice("interfaceStyle", STYLES))
        .says("Glass uses Liquid Glass. Classic is flat, like Dia.")
        .keys("liquid glass glass classic flat translucent transparency glow frosted")
        .when(When::GlassAvailable, ""),
    row("appearance.glassTint", Appearance, "Look", "Glass tint", Control::Custom(C::GlassTint))
        .says("How much the profile color tints the glass.")
        .keys("liquid glass tint strength intensity colour color glossy tint amount profile colour theme tint glass with the profile colour")
        .when(When::Glass, "Choose the Glass style to use this"),
    row("appearance.elementOutlines", Appearance, "Look", "Outlines around tiles and fields", Toggle("elementOutlines"))
        .says("Off is flatter, like Arc.")
        .keys("outline outlines border borders edge stroke ring flat arc pinned tiles top apps address field clean"),
    row("appearance.extendWebsiteColor", Appearance, "Look", "Extend website color into tab bar", Toggle("extendWebsiteColor"))
        .keys("theme color tint colour"),
    row("appearance.selectedTabGlow", Appearance, "Look", "Glow around the selected tab", Popup("selectedTabGlow", GLOWS))
        .says("Full is Dia's.")
        .keys("glow shadow halo highlight selected tab active tab"),
    row("appearance.selectedTopApp", Appearance, "Look", "Selected Top App", Popup("selectedTopApp", SELECTED_TOP_APP))
        .says("How the selected pinned tile looks.")
        .keys("ring outline outlined border fill filled top apps pinned tile pinned tab selected tile active tile white ring classic")
        .when(When::Outlines, "Turn on Outlines around tiles and fields to use this"),
    row("appearance.appIcon", Appearance, "Look", "App Icon", Control::Custom(C::AppIcon))
        .says(APP_ICON_PLACES)
        .keys("dock icon taskbar icon window icon logo")
        .when(When::AppIcons, ""),
    row("appearance.appIconTintWithTheme", Appearance, "Look", "Tint the Default icon with the profile color", Toggle("appIconTintWithTheme"))
        .explains("Off keeps the Default icon as it ships, whichever profile is active.")
        .keys("dock icon app icon tint colour color profile theme winter neutral untinted space")
        .when(if ardia_state::platform::PlatformProfile::current().capabilities.app_icon_tint() { When::AppIcons } else { When::Unavailable }, ""),
    row("appearance.interfaceScale", Appearance, "Size and text", "Interface size", Control::Custom(C::InterfaceSize))
        .says("Resizes Ardia, not web pages.")
        .keys("scale scaling ui scale ui size interface scale zoom zoom interface fractional scaling 1440p 4k high resolution retina bigger smaller larger display monitor density accessibility low vision"),
    row("appearance.defaultPageZoom", Appearance, "Size and text", "Default page zoom", Control::Custom(C::DefaultPageZoom))
        .says("Sites you zoom yourself keep their own zoom.")
        .keys("page zoom default zoom zoom level web page size page size text size bigger smaller larger accessibility low vision"),
    row("appearance.sidebarTextSize", Appearance, "Size and text", "Sidebar text size", Control::Custom(C::SidebarTextSize))
        .says("Titles and icons in the sidebar.")
        .keys("bigger text larger text large text text size small text readability readable low vision accessibility a11y tab titles arc")
        .when(When::Sidebar, NEEDS_SIDEBAR),
    row("appearance.sidebarTextContrast", Appearance, "Size and text", "Higher contrast sidebar text", Control::Custom(C::HighContrast))
        .says("Stronger text and icons in the sidebar.")
        .keys("contrast high contrast increase contrast grey text gray text light text faint readability readable low vision accessibility a11y wcag bold")
        .when(When::Sidebar, NEEDS_SIDEBAR),
    row("appearance.addressBarAction", Appearance, "Toolbar", "Address bar quick action", Popup("addressBarAction", ADDRESS_BAR_ACTION))
        .explains("The button at the end of the address bar.")
        .keys("address bar quick action customize address bar address bar button page action bookmark copy url share find on page find in page star copy link pick choose picker arc url bar location bar"),
    row("appearance.minimalismMode", Appearance, "Toolbar", "Minimalism mode", Toggle("minimalismMode"))
        .explains("Just tabs and the page, no toolbar.")
        .keys("minimal minimalism minimalist clean compact zen simple distraction free no toolbar hide toolbar search browser quiet focus"),
    row("appearance.minimalismPinnedIcons", Appearance, "Toolbar", "Minimalism tiles", Popup("minimalismPinnedIcons", MINIMALISM_PINNED_ICONS))
        .says("Letters or each site’s logo on Top Apps. With Letters, right-click a tile to change its letters.")
        .keys("minimalism minimal letters letter initials logos logo site logos favicons favicon site icons icons top apps tiles")
        .when(When::Minimalism, "Turn on Minimalism mode to use this"),
    row("appearance.addressBar", Appearance, "Toolbar", "Address bar", CardChoice("addressBar", ADDRESS_BAR))
        .says("In the toolbar or in the sidebar.")
        .keys("url bar location bar toolbar address bar address field omnibox url field address bar in sidebar arc dia")
        .when(When::SidebarAddress, "Use the sidebar and turn off Minimalism mode"),
    row("appearance.commandBarPlacement", Appearance, "Toolbar", "⌘L opens the command bar", Control::Custom(C::CommandBarPlacement))
        .says("Shows the address over the middle of the page, like Arc.")
        .keys("cmd l command l ctrl l command bar command palette centred centered middle floating arc url bar location bar click click address click url"),
    row("appearance.commandBarOnClick", Appearance, "Toolbar", "Also center when clicking the address", Control::Custom(C::CommandBarOnClick))
        .keys("click address click url centred on click command bar on click")
        .when(When::CentredCommandBar, "Choose In the center for ⌘L and turn off Minimalism mode"),
    row("appearance.compactToolbar", Appearance, "Toolbar", "Compact toolbar", Toggle("compactToolbar"))
        .says("A shorter toolbar, so pages get more room.")
        .keys("toolbar height smaller toolbar thin toolbar slim dense helium video 16:9 black bars url bar")
        .when(When::ToolbarAddress, "Put the address in the toolbar and turn off Minimalism mode"),
    row("appearance.hideToolbarWhileScrolling", Appearance, "Toolbar", "Shrink toolbar while scrolling", Toggle("hideToolbarWhileScrolling"))
        .says("Scrolling down shrinks the toolbar to a thin strip.")
        .keys("hide toolbar auto hide toolbar toolbar hides address bar hides collapse compact scroll shrink shrinking")
        .when(When::StandardLayout, "Turn off Minimalism mode to use this"),
    row("appearance.showFullUrl", Appearance, "Toolbar", "Show full address", Toggle("showFullUrl"))
        .says("Shows the path as well as the site. Point at the address to see it any time.")
        .keys("address url https full url address bar path query")
        .when(When::StandardLayout, "Turn off Minimalism mode to use this"),
    row("appearance.addressBarButtons", Appearance, "Toolbar", "Address bar buttons", Popup("addressBarButtons", ADDRESS_BAR_BUTTONS))
        .says("Show on hover hides them until you point at the address bar.")
        .keys("hover always show always visible site controls split view bookmark copy url buttons icons extensions pinned extensions clean arc url bar location bar")
        .when(When::StandardLayout, "Turn off Minimalism mode to use this"),
    row("appearance.bookmarksBar", Appearance, "Toolbar", "Bookmarks bar", Control::Custom(C::BookmarksBar))
        .says("Below the toolbar. ⇧⌘B toggles it.")
        .keys("bookmarks bar favorites bar favourites bar toolbar hide bookmarks show bookmarks show bookmarks bar bookmark button star bookmarks menu copy url arc no bookmarks"),
    row("appearance.pageFrame", Appearance, "Page frame", "Frame around the page", Control::Custom(C::PageFrame))
        .says("0 is borderless.")
        .keys("border borderless edge to edge margin inset padding rounded corners corner radius frame gap full bleed arc compact no borders frameless borderless mode")
        .when(When::StandardLayout, "Turn off Minimalism mode to use this"),
    row("appearance.fullScreenFrame", Appearance, "Page frame", "In full screen", Control::Custom(C::FullScreenFrame))
        .says("Keep the frame, or remove it.")
        .keys("fullscreen full screen borderless edge to edge zero none frame inset margin zero in full screen auto hide autohide sidebar tabs hidden")
        .when(When::Framed, "Turn off Minimalism mode and set the page frame above 0"),
    row("appearance.dragWindowFromAnySite", Appearance, "Page frame", "Drag the window from the top of any site", Toggle("dragWindowFromAnySite"))
        .explains("Drag a blank part of a site's own toolbar to move the window. Links, buttons and text work as usual.")
        .keys("drag window move window website header site toolbar top of page title bar reposition")
        .when(if ardia_state::platform::PlatformProfile::current().capabilities.drag_website_header() { When::Always } else { When::Unavailable }, ""),
    row("appearance.tabCornerRadius", Appearance, "Page frame", "Tab corners", Control::Custom(C::TabCorners))
        .says("How round tab corners are. 10 pt is Dia's.")
        .keys("corner corners radius rounded round square tab shape tab corners rounded tabs pill"),
    row("appearance.windowButtons", Appearance, "Window buttons", "Window buttons", Popup("windowButtons", WINDOW_BUTTONS))
        .says("Ardia's own minimize, maximize and close at the top right, traffic lights at the top left, or the desktop's own title bar and buttons where the desktop draws them.")
        .keys("window controls title bar titlebar close button minimize maximize traffic lights gnome kde native decorations linux hidden none tiling i3 sway hyprland button layout desktop system frame client side server side")
        .when(When::WindowButtons, ""),
    row("automations.calendarAccess", Automations, "Calendar", "Calendar access", Note)
        .keys("connect calendar google calendar outlook icloud")
        .when(When::CalendarSource, ""),
    row("automations.meetingAlert", Automations, "Calendar", "Meeting alert", Note)
        .keys("reminder join popup show next meeting alert")
        .when(When::Calendar, NEEDS_CALENDAR),
    row("automations.meetingAlertCondition", Automations, "Calendar", "Show alerts", Note)
        .says("With Always, alerts also show while you're in another app.")
        .keys("system alerts banner")
        .when(When::Calendar, NEEDS_CALENDAR),
    row("automations.calendarPreview", Automations, "Calendar", "Show calendar preview", Note)
        .says("Hover a pinned calendar tab to see your day.")
        .keys("hover")
        .when(When::Calendar, NEEDS_CALENDAR),
    row("automations.countdown", Automations, "Calendar", "Countdown to next meeting", Note)
        .says("How long before a meeting the badge appears.")
        .keys("countdown minutes lead time next meeting start countdown now dismiss show time to next meeting")
        .when(When::Calendar, NEEDS_CALENDAR),
    row("automations.groupMeetingTabs", Automations, "Calendar", "Group tabs for meetings", Toggle("autoGroupMeetingTabs"))
        .says("Joining a call puts its tabs in a group.")
        .keys("zoom meet call tab groups automatically group tabs for meetings calendar"),
    row("automations.liveFolders", Automations, "Live folders", "Live folders", Note)
        .explains("Right-click the sidebar and choose New Live Folder.")
        .keys("new live folder hidden refresh stack stacked pull requests group stacked pull requests completed merged closed show completed pull requests"),
    row("automations.github", Automations, "Live folders", "GitHub", Note)
        .says("Your pull requests and review requests.")
        .keys("pull requests connect"),
    row("automations.bitbucket", Automations, "Live folders", "Bitbucket", Note)
        .says("Your open pull requests.")
        .keys("pull requests connect"),
    row("automations.notion", Automations, "Live folders", "Notion", Note)
        .says("Recently edited pages.")
        .keys("documents connect"),
    row("automations.confluence", Automations, "Live folders", "Confluence", Note)
        .says("Pages you created, edited or watch.")
        .keys("documents atlassian connect"),
    row("automations.gdrive", Automations, "Live folders", "Google Drive", Note)
        .says("Recently changed documents.")
        .keys("documents docs connect"),
    row("automations.linkRules", Automations, "Link routing", "Rules", Note)
        .explains("The first rule that matches a link decides where it opens.")
        .keys("arc air traffic control atc links from other apps route links open links in profile default browser work profile rule add rule tab group group link rules hooks hooks.json link.opening automation link hooks from hooks.json"),
    row("automations.linkFallback", Automations, "Link routing", "Links no rule catches", Note)
        .says("Where links open when no rule decides.")
        .keys("everything else fallback otherwise air traffic control links from other apps"),
    row("automations.linkFallbackGroup", Automations, "Link routing", "Tab group", Note)
        .says("The group these links join.")
        .keys("everything else fallback tab group group"),
    row("automations.testLink", Automations, "Link routing", "Test a link", Note)
        .says("See where a link would open, without opening it.")
        .keys("air traffic control atc test preview check try a link"),
    row("automations.appLinks", Automations, "Link routing", "Sites allowed to open apps", Note)
        .says("Sites that open another app without asking first.")
        .keys("external apps protocol handlers zoom links apps allowed to open links"),
    row("plugins.official", Plugins, "Official", "Official plugins", Control::Custom(C::OfficialPlugins))
        .keys("official plugins built in first party ardia plugins install")
        .when(When::OfficialPlugins, ""),
    row("plugins.cli", Plugins, "Official", "Command Line", Control::Custom(C::OfficialPlugins))
        .says("Drive Ardia from your terminal or an agent.")
        .keys("official plugin built in plugin command line commandline control let programs control ardia ardia command cli automation agent terminal control pill show the control pill stop programs you let in programs on your path allow always allow revoke 允许程序控制 显示控制胶囊")
        .when(When::OfficialCli, ""),
    row("plugins.ai", Plugins, "Official", "AI", Control::Custom(C::OfficialPlugins))
        .says("Chat that can use your tabs, on your Claude plan.")
        .keys("official plugin built in plugin ai")
        .when(When::OfficialAi, ""),
    row("plugins.plugins", Plugins, "Your plugins", "Plugins", Control::Custom(C::PluginList))
        .says("Yours stay off until you turn them on.")
        .keys("plugin add-on addon install plugin ardia plugins"),
    row("shortcuts.ctrlTab", Shortcuts, "Keyboard", "⌃Tab goes to", Control::Custom(C::CtrlTab))
        .keys("ctrl tab control tab tab switcher"),
    row("shortcuts.undoReopensClosedTab", Shortcuts, "Keyboard", "⌘Z undoes closing and moving tabs", Toggle("undoReopensClosedTab"))
        .says("Outside text fields, ⌘Z also undoes moving, pinning and filing tabs, and ⇧⌘Z redoes. In a text field, ⌘Z still undoes typing.")
        .keys("undo undo close tab reopen restore tab arc cmd z"),
    row("shortcuts.extensionShortcuts", Shortcuts, "Keyboard", "Extension commands", Button("Edit…", Act::Url("chrome://extensions/shortcuts")))
        .says("Shortcuts that extensions add.")
        .keys("hotkeys extension shortcuts"),
    row("shortcuts.menuCommands", Shortcuts, "Keyboard", "Keyboard shortcuts", Control::Custom(C::ShortcutList))
        .keys("shortcuts keyboard shortcuts hotkeys keybindings remap menu shortcuts customize keyboard shortcuts"),
    row("shortcuts.peekModifier", Shortcuts, "Clicks", "Peek a link with", Popup("peekModifier", PEEK_WITH))
        .says("Opens the link in a preview over the page.")
        .keys("peek preview shift click option click arc"),
    row("shortcuts.splitLinkModifier", Shortcuts, "Clicks", "Open a link in split view with", Popup("splitLinkModifier", SPLIT_WITH))
        .says("Opens the link in a pane beside the page.")
        .keys("split view split screen side by side option click alt click option shift click download dia"),
    row("shortcuts.cmdClickCreatesTabGroup", Shortcuts, "Clicks", "⌘-clicking links creates tab groups", Toggle("cmdClickCreatesTabGroup"))
        .says("Puts the link's background tab in a tab group with the page you clicked it on.")
        .keys("command click cmd click control click ctrl click tab group auto group automatic grouping group tabs nested tabs background tab"),
    row("shortcuts.optShiftClickOpensInGroup", Shortcuts, "Clicks", "⌥⇧-click a tab to group it with the current tab", Toggle("optShiftClickOpensInGroup"))
        .says("Opens the tab in a group with the current tab.")
        .keys("option shift click split"),
    row("shortcuts.mouseGestures", Shortcuts, "Clicks", "Mouse gestures", Toggle("mouseGestures"))
        .explains("Hold the right button and draw on a page: ← Back, → Forward, ↑↓ Reload, ↓→ Close Tab, ←↑ Reopen Closed Tab, →↑ New Tab, ↑← and ↑→ switch tabs. A right-click without drawing still opens the menu.")
        .keys("mouse gesture gestures right click drag right drag draw edge vivaldi opera"),
    row("shortcuts.middleClickAutoscroll", Shortcuts, "Clicks", "Middle-click autoscroll", Toggle("middleClickAutoscroll"))
        .explains("Press the middle button on a page, then move the pointer to scroll. Click to stop. Takes effect after you quit and reopen Ardia.")
        .keys("autoscroll auto scroll middle click middle button wheel click scroll pan panning windows linux firefox")
        .when(MAC_ONLY, ""),
    row("advanced.commandScrollZoom", Advanced, "Browsing", "Zoom pages with ⌘-scroll", Toggle("commandScrollZoom"))
        .says("Sites that use ⌘-scroll themselves, like maps, still get it.")
        .keys("scroll wheel mouse wheel command scroll cmd scroll ctrl scroll mouse zoom wheel zoom accidental zoom page zoom pinch bettermouse"),
    row("advanced.chromeSettings", Advanced, "Browsing", "Chromium settings", Button("Open Chromium Settings", Act::Url("chrome://settings")))
        .says("Chrome's own settings, for fonts, languages and more.")
        .keys("chrome://settings font font size fonts accessibility languages chrome settings"),
    row("advanced.memorySaver", Advanced, "Performance", "Memory Saver", Control::Custom(C::MemorySaver))
        .explains("How hard Ardia works to free memory.")
        .keys("sleep sleeping tabs tab sleeping discard hibernate memory ram inactive tabs unload suspend performance moderate balanced maximum memory savings profiles launch extensions lazy defer load profiles when opened idle inactive timeout unload inactive profiles"),
    row("advanced.sleepUnusedTabsAfter", Advanced, "Performance", "Sleep tabs unused for", Popup("sleepUnusedTabsAfter", SLEEP_UNUSED))
        .explains("Includes pinned tabs. A sleeping tab sends no notifications until you open it.")
        .keys("sleep unload unused tabs inactive tabs pinned tabs idle tabs discard free memory ram timeout after hours suspend hibernate memory saver")
        .when(When::MemorySaver, "Turn on Memory Saver to use this"),
    row("advanced.keepActiveSites", Advanced, "Performance", "Keep these sites awake", Control::Custom(C::KeptSites))
        .says("These sites stay awake and don’t trigger busy tab warnings.")
        .keys("sleep never sleep keep awake exceptions discard hibernate memory saver memory always keep these sites active")
        .when(When::KeptSites, "Turn on Memory Saver or busy tab warnings to use this"),
    row("advanced.batterySaver", Advanced, "Performance", "Battery Saver", Control::Custom(C::BatterySaver))
        .keys("energy energy saver low power mode performance power"),
    row("advanced.busyTabWarnings", Advanced, "Performance", "Warn about busy background tabs", Toggle("busyTabWarnings"))
        .says("When a hidden tab keeps the processor busy for 2 minutes.")
        .keys("cpu processor energy power battery busy background tabs high cpu fan hot sleep tab keep running"),
    row("advanced.pageEngine", Advanced, "Web engine", "Default engine in Automatic mode", Control::Custom(C::PageEngine))
        .says("Unless a website rule says otherwise.")
        .keys("open pages in engine webkit chromium safari drm netflix fairplay widevine reset recommended use recommended default")
        .when(When::AutomaticEngine, NEEDS_AUTOMATIC),
    row("advanced.websiteEngines", Advanced, "Web engine", "Engine per site", Control::Custom(C::WebsiteEngines))
        .says("Sites that always open in a chosen engine.")
        .keys("opens in site engine rule webkit chromium website rules drm netflix disney hbo max prime video hulu spotify apple tv apple music fairplay widevine streaming tencent video v.qq.com audible audiobooks canal+ canalplus mycanal youtube tv tv.youtube.com osn+ osnplus anghami u-next unext open streaming sites in webkit")
        .when(When::AutomaticEngine, NEEDS_AUTOMATIC),
    row("advanced.offerWebKitForProtectedVideo", Advanced, "Web engine", "Offer WebKit when a video won't play", Toggle("offerWebKitForProtectedVideo"))
        .says("When a Chromium page can't play protected video, Ardia offers to open it in WebKit.")
        .keys("drm protected video prompt open in webkit fairplay streaming stay on page drm prompt")
        .when(When::AutomaticEngine, NEEDS_AUTOMATIC),
    row("advanced.engineSwitchKeepsPage", Advanced, "Switching engines", "Keep the page on screen while it switches", Toggle("engineSwitchKeepsPage"))
        .says("The old page stays up until the other engine draws it, up to 3 seconds.")
        .keys("seamless swap flash blank reload scroll position same scroll position switch engine switching engines open in webkit open in chromium 3 seconds drawn")
        .when(When::WebKitOffered, ""),
    row("advanced.engineSwitchAsksAboutUnsavedWork", Advanced, "Switching engines", "Ask before reloading a page you've typed in", Toggle("engineSwitchAsksAboutUnsavedWork"))
        .explains("Switching engines reloads the page, which can lose unsent text.")
        .keys("unsaved form input confirm warn stay on page switch engine switching engines text you haven't sent lost")
        .when(When::WebKitOffered, ""),
    row("advanced.engineSwitchCarriesSiteData", Advanced, "Switching engines", "Bring sign-ins along", Toggle("engineSwitchCarriesSiteData"))
        .explains("Copies cookies to the other engine when switching.")
        .keys("bring sign-ins cookies site data sign in logged out local storage session switch engine separate sign-ins saved data stay signed in")
        .when(When::WebKitOffered, ""),
    row("advanced.webKitFraudWarnings", Advanced, "WebKit pages", "Warn about fraudulent websites", Toggle("webKitFraudWarnings"))
        .says("WebKit pages warn before a deceptive site opens.")
        .keys("safe browsing phishing malware fraud deceptive security warning google tencent safe browsing lists addresses")
        .when(When::WebKitInUse, NEEDS_WEBKIT),
    row("advanced.enginesDiffer", Advanced, "WebKit pages", "How engines differ", Link(Act::Command("settings:sub:engines:differ")))
        .says("Sign-ins, passkeys, and what WebKit pages can't do.")
        .keys("cookies site data sign in logged out separate sign-ins extensions ad blocker ublock content blocker passkey webauthn icloud keychain passwords app security key passkeys widevine streaming webkit limitations limitations not supported unsupported passkeys security keys picture in picture client hints midi casting chromecast chrome.debugger webrequest removeparam about engines how automatic works")
        .when(When::WebKitInUse, NEEDS_WEBKIT),
    row("advanced.programControl", Advanced, "Automation", "Let programs control Ardia", Toggle("cliControl"))
        .explains("Programs like the ardia command can act in your signed-in pages.")
        .keys("control cli automation agent stop turn control back on devtools remote debugging control pill let the ardia command control ardia programs you run open read logins ardia command")
        .when(When::NoOfficialCli, ""),
    row("advanced.cliPrivateWindows", Advanced, "Automation", "Let programs open private windows", Toggle("cliPrivateWindows"))
        .explains(CLI_PRIVATE_WINDOWS_LINE)
        .keys("private incognito window cli ardia command agent private browsing session open private windows programs")
        .when(When::NoOfficialCli, ""),
    row("advanced.showCliPill", Advanced, "Automation", "Show the control pill", Toggle("showCliPill"))
        .explains(CONTROL_PILL_LINE)
        .keys("cli control pill is controlling agent claude code codex hide dismiss turn off banner indicator stop icon compact")
        .when(When::NoOfficialCli, ""),
    row("advanced.automationRules", Advanced, "Automation", "Automation rules", Note)
        .explains("Rules from hooks.json and config.json stay off until you approve them.")
        .keys("hooks hooks.json approve launchactions address bar providers rules"),
];

mod addresses;
pub use addresses::*;

pub fn rows_for(pane: Pane) -> impl Iterator<Item = &'static Row> {
    ROWS.iter().filter(move |row| row.pane == pane)
}

pub const SETTING_ALIASES: &[(&str, &str)] = &[
    ("profiles.searchControlled", "general.searchControlled"),
    ("profiles.searchEngine", "general.searchEngine"),
    ("profiles.otherEngines", "general.otherEngines"),
    ("profiles.siteSearch", "general.siteSearch"),
    ("profiles.suggestWhileTyping", "general.suggestWhileTyping"),
    (
        "profiles.showSelectionSearch",
        "general.showSelectionSearch",
    ),
    (
        "tabs.hideToolbarWhileScrolling",
        "appearance.hideToolbarWhileScrolling",
    ),
    ("advanced.showFullUrl", "appearance.showFullUrl"),
    ("plugins.commandLine", "plugins.cli"),
    ("appearance.ctrlTab", "tabs.ctrlTab"),
    ("appearance.tabSwitcherView", "tabs.tabSwitcherView"),
    ("appearance.afterClosingTab", "tabs.afterClosingTab"),
];

pub fn resolve_id(id: &str) -> &str {
    SETTING_ALIASES
        .iter()
        .find(|(from, _)| *from == id)
        .map_or(id, |(_, to)| *to)
}

pub fn address_bar_choice(settings: &Settings) -> (&'static str, &'static str) {
    ADDRESS_BAR_ACTION
        .iter()
        .copied()
        .find(|(value, _)| *value == settings.address_bar_action.key())
        .unwrap_or(ADDRESS_BAR_ACTION[0])
}

pub fn toggle_title(key: &str) -> Option<&'static str> {
    ROWS.iter()
        .find(|row| match row.control {
            Control::Toggle(toggle) => toggle == key,
            Control::Custom(Custom::ProfileFlag(flag)) => {
                crate::settings::panes::flag_key(flag) == key
            }
            _ => row.id.rsplit('.').next() == Some(key),
        })
        .map(|row| row.title)
}

pub fn find(id: &str) -> Option<&'static Row> {
    let id = resolve_id(id);
    ROWS.iter().find(|row| row.id == id)
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !(c.is_alphanumeric() || "⌘⌥⇧⌃".contains(c)))
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

fn finds(candidate: &str, word: &str) -> bool {
    candidate.starts_with(word)
        || (word.chars().any(crate::i18n::is_cjk) && candidate.contains(word))
}

fn starts_a_word(text: &str, word: &str) -> bool {
    words(text).any(|candidate| finds(&candidate, word))
}

fn shown_forms(english: &'static str) -> [&'static str; 2] {
    [english, crate::i18n::t(english)]
}

fn row_texts(row: &Row) -> [&'static str; 5] {
    [
        row.title,
        row.section,
        row.pane.title(),
        row.keywords,
        row.description,
    ]
}

fn row_fields(row: &Row) -> [[&'static str; 2]; 5] {
    row_texts(row).map(shown_forms)
}

pub fn tier(row: &Row, query: &str) -> Option<u8> {
    let wanted: Vec<String> = words(query).collect();
    if wanted.is_empty() {
        return None;
    }
    let fields = row_fields(row);
    let mut best = 0u8;
    for word in &wanted {
        let at = fields
            .iter()
            .position(|forms| forms.iter().any(|field| starts_a_word(field, word)))?;
        best = best.max(at as u8);
    }
    Some(best)
}

pub fn match_ranges(text: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let wanted: Vec<String> = words(query).collect();
    let mut out = Vec::new();
    let mut start = None;
    let push = |begin: usize, end: usize, out: &mut Vec<std::ops::Range<usize>>| {
        let word = text[begin..end].to_lowercase();
        if let Some(found) = wanted
            .iter()
            .filter(|w| word.starts_with(w.as_str()))
            .map(|w| w.len())
            .max()
        {
            let mut cut = begin;
            let mut seen = 0;
            for (offset, c) in text[begin..end].char_indices() {
                if seen >= found {
                    break;
                }
                seen += c.to_lowercase().map(char::len_utf8).sum::<usize>();
                cut = begin + offset + c.len_utf8();
            }
            out.push(begin..cut);
        }
    };
    for (at, c) in text.char_indices() {
        let word_char = c.is_alphanumeric() || "⌘⌥⇧⌃".contains(c);
        match (word_char, start) {
            (true, None) => start = Some(at),
            (false, Some(begin)) => {
                push(begin, at, &mut out);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(begin) = start {
        push(begin, text.len(), &mut out);
    }
    for word in wanted.iter().filter(|w| w.chars().any(crate::i18n::is_cjk)) {
        for (at, found) in text.match_indices(word.as_str()) {
            let range = at..at + found.len();
            if !out
                .iter()
                .any(|known| known.start < range.end && range.start < known.end)
            {
                out.push(range);
            }
        }
    }
    out.sort_by_key(|range| range.start);
    out
}

pub fn keyword_note(row: &Row, query: &str) -> Option<(String, Vec<std::ops::Range<usize>>)> {
    let wanted: Vec<String> = words(query).collect();
    if wanted.is_empty() {
        return None;
    }
    let [title, section, pane, _, _] = row_fields(row);
    let shown: Vec<&str> = [title, section, pane].into_iter().flatten().collect();
    let covered = wanted
        .iter()
        .all(|word| shown.iter().any(|field| starts_a_word(field, word)));
    if covered {
        return None;
    }
    let phrases = crate::settings::keyword_phrases::phrases(row.id)?;
    let phrase = phrases.iter().find(|phrase| {
        wanted.iter().any(|word| {
            !shown.iter().any(|field| starts_a_word(field, word)) && starts_a_word(phrase, word)
        })
    })?;
    let ranges = match_ranges(phrase, query);
    let prefix = crate::i18n::t("Also called \u{201c}");
    let shift = prefix.len();
    Some((
        format!("{prefix}{phrase}\u{201d}"),
        ranges
            .into_iter()
            .map(|range| range.start + shift..range.end + shift)
            .collect(),
    ))
}

pub fn matches(row: &Row, query: &str) -> bool {
    query.trim().is_empty() || tier(row, query).is_some()
}

pub fn search(query: &str, settings: &Settings) -> Vec<&'static Row> {
    search_in(query, settings, &System::default())
}

type RowWords = [Vec<String>; 5];

fn row_words_in(locale: crate::i18n::Locale) -> Vec<RowWords> {
    ROWS.iter()
        .map(|row| {
            row_texts(row).map(|field| {
                let mut found: Vec<String> = words(field).collect();
                if let Some(local) = crate::i18n::lookup(locale, field) {
                    found.extend(words(local));
                }
                found
            })
        })
        .collect()
}

fn row_words() -> &'static [RowWords] {
    static ENGLISH: std::sync::OnceLock<Vec<RowWords>> = std::sync::OnceLock::new();
    static CHINESE: std::sync::OnceLock<Vec<RowWords>> = std::sync::OnceLock::new();
    match crate::i18n::active() {
        crate::i18n::Locale::English => {
            ENGLISH.get_or_init(|| row_words_in(crate::i18n::Locale::English))
        }
        crate::i18n::Locale::SimplifiedChinese => {
            CHINESE.get_or_init(|| row_words_in(crate::i18n::Locale::SimplifiedChinese))
        }
    }
}

fn tier_of(fields: &RowWords, wanted: &[String]) -> Option<u8> {
    if wanted.is_empty() {
        return None;
    }
    let mut best = 0u8;
    for word in wanted {
        let at = fields
            .iter()
            .position(|field| field.iter().any(|candidate| finds(candidate, word)))?;
        best = best.max(at as u8);
    }
    Some(best)
}

pub fn search_in(query: &str, settings: &Settings, system: &System) -> Vec<&'static Row> {
    let wanted: Vec<String> = words(query).collect();
    let fields = row_words();
    let mut hits: Vec<(u8, usize, &'static Row)> = ROWS
        .iter()
        .enumerate()
        .filter(|(_, row)| row.searchable_in(settings, system))
        .filter_map(|(index, row)| tier_of(&fields[index], &wanted).map(|tier| (tier, index, row)))
        .collect();
    hits.sort_by_key(|(tier, index, _)| (*tier, *index));
    hits.into_iter().map(|(_, _, row)| row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_hit(query: &str, settings: &Settings, id: &str) -> bool {
        search(query, settings).iter().any(|row| row.id == id)
    }

    fn top_hit(query: &str, settings: &Settings) -> Option<&'static str> {
        search(query, settings).first().map(|row| row.id)
    }

    fn row(id: &str) -> &'static Row {
        find(id).expect(id)
    }

    #[test]
    fn hidden_helper_text_is_still_searchable() {
        for (id, query) in [
            ("tabs.balancedTopApps", "four"),
            ("tabs.pinnedTabsReopenAtPinnedUrl", "customize"),
            ("general.updateChannel", "nightly"),
            ("advanced.pageEngine", "open pages in"),
        ] {
            let setting = row(id);
            assert!(!setting.explained, "{id}");
            assert!(matches(setting, query), "{query}");
        }
    }

    #[test]
    fn inputs_matching_and_keyword_notes() {
        assert_eq!(keep_active_site_of("  YouTube.com/ "), "youtube.com");
        assert_eq!(
            keep_active_site_of("HTTPS://Mail.Google.com/a"),
            "https://mail.google.com/a"
        );
        assert!(
            keep_active_site_valid("youtube.com")
                && keep_active_site_valid("[*.]example.com")
                && keep_active_site_valid("localhost")
        );
        assert!(
            !keep_active_site_valid("not a site")
                && !keep_active_site_valid("")
                && !keep_active_site_valid("nodots")
        );
        assert_eq!(
            custom_new_tab_url("example.com").as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            custom_new_tab_url("about:blank").as_deref(),
            Some("about:blank")
        );
        assert!(
            custom_new_tab_url("javascript:alert(1)").is_none() && custom_new_tab_url("").is_none()
        );
        assert_eq!(
            match_ranges("Frame around the page", "fra pa"),
            vec![0..3, 17..19]
        );
        assert!(match_ranges("Frame", "zz").is_empty());
        let (note, ranges) =
            keyword_note(row("tabs.littleArdiaShortcutFromAnyApp"), "new little").expect("a note");
        assert_eq!(note, "Also called \u{201c}new little ardia window\u{201d}");
        assert_eq!(
            ranges.iter().map(|r| &note[r.clone()]).collect::<Vec<_>>(),
            ["new", "little"]
        );
        assert!(keyword_note(row("appearance.pageFrame"), "frame").is_none());
    }

    #[test]
    fn panes_sections_and_keys_are_consistent() {
        let titles: Vec<&str> = Pane::ALL.iter().map(|p| p.title()).collect();
        assert_eq!(
            titles,
            [
                "General",
                "Profiles",
                "Tabs",
                "Appearance",
                "Automations",
                "Plugins",
                "Shortcuts",
                "Advanced"
            ]
        );
        let settings = Settings::default();
        for pane in Pane::ALL {
            assert!(rows_for(pane).next().is_some(), "{pane:?}");
            let mut seen: Vec<&str> = Vec::new();
            for row in rows_for(pane) {
                if seen.last() != Some(&row.section) {
                    assert!(!seen.contains(&row.section), "{} split", row.section);
                    seen.push(row.section);
                }
            }
        }
        let mut ids = HashSet::new();
        for row in ROWS {
            assert!(ids.insert(row.id), "{} twice", row.id);
            assert!(
                row.id.starts_with(&row.pane.title().to_lowercase()),
                "{}",
                row.id
            );
            let keys: Vec<&str> = match row.control {
                Control::Toggle(k)
                | Control::Popup(k, _)
                | Control::Segmented(k, _)
                | Control::Cards(k, _) => vec![k],
                Control::Checklist(items) => items.iter().map(|(k, _)| *k).collect(),
                _ => vec![],
            };
            for key in keys {
                assert!(settings.get(key).is_some(), "{key} is not a setting");
            }
        }
    }

    #[test]
    fn row_ordering_visibility_and_search_ranking() {
        let settings = Settings::default();
        let pos = |pane, id| rows_for(pane).position(|r| r.id == id).expect(id);
        assert_eq!(
            pos(Pane::Tabs, "tabs.sleepingTabs") + 1,
            pos(Pane::Tabs, "tabs.pinnedTabsReopenAtPinnedUrl")
        );
        assert_eq!(
            pos(Pane::Tabs, "tabs.pinnedTabsReopenAtPinnedUrl") + 1,
            pos(Pane::Tabs, "tabs.closedTopAppTiles")
        );
        assert_eq!(
            pos(Pane::Advanced, "advanced.memorySaver") + 1,
            pos(Pane::Advanced, "advanced.sleepUnusedTabsAfter")
        );

        let sleep = row("advanced.sleepUnusedTabsAfter");
        assert!(sleep.shown(&settings));
        assert!(!sleep.shown(&Settings {
            memory_saver: false,
            ..Settings::default()
        }));
        assert_eq!(sleep.needs, "Turn on Memory Saver to use this");

        let g = row("shortcuts.mouseGestures");
        assert_eq!(
            (g.pane, g.section, g.title),
            (Pane::Shortcuts, "Clicks", "Mouse gestures")
        );
        assert_eq!(
            (g.control, g.explained),
            (Control::Toggle("mouseGestures"), true)
        );
        assert_eq!(
            g.description,
            "Hold the right button and draw on a page: ← Back, → Forward, ↑↓ Reload, ↓→ Close Tab, ←↑ Reopen Closed Tab, →↑ New Tab, ↑← and ↑→ switch tabs. A right-click without drawing still opens the menu."
        );
        assert!(g.shown(&settings));

        for (query, id) in [
            ("switching tabs", "tabs.ctrlTab"),
            ("switching tabs", "tabs.tabSwitcherView"),
            ("switching tabs", "tabs.afterClosingTab"),
            ("pinned url closed", "tabs.pinnedTabsReopenAtPinnedUrl"),
            ("reopen pinned", "tabs.pinnedTabsReopenAtPinnedUrl"),
            ("pinned", "tabs.pinnedTabsReopenAtPinnedUrl"),
            ("unused tabs", "advanced.sleepUnusedTabsAfter"),
            ("mouse gestures", "shortcuts.mouseGestures"),
            ("mouse gesture", "shortcuts.mouseGestures"),
            ("right drag", "shortcuts.mouseGestures"),
            ("edge", "shortcuts.mouseGestures"),
            ("dark", "appearance.theme"),
            ("borderless", "appearance.pageFrame"),
        ] {
            assert!(has_hit(query, &settings, id), "{query}");
        }
        assert_eq!(
            top_hit("mouse gestures", &settings),
            Some("shortcuts.mouseGestures")
        );
        assert_eq!(top_hit("frame", &settings), Some("appearance.pageFrame"));
        assert_eq!(top_hit("ublock", &settings), Some("general.blockAds"));
        assert!(search("zzzz-nothing", &settings).is_empty() && search("", &settings).is_empty());

        let no_min = Settings {
            minimalism_mode: false,
            ..Settings::default()
        };
        let tiles = row("appearance.minimalismPinnedIcons");
        assert!(!tiles.shown(&no_min) && has_hit("minimalism tiles", &no_min, tiles.id));
        let top = Settings {
            tab_layout: ardia_state::model::TabLayout::Top,
            ..Settings::default()
        };
        assert!(!row("tabs.sidebarSide").shown(&top));
    }

    fn mac_system() -> System {
        System {
            default_browser: Some(false),
            login_items: true,
            calendar_source: true,
            calendar: true,
            app_icons: true,
            sync_on: true,
            webkit: true,
            updater: true,
            official_plugins: true,
            official_cli: true,
            official_cli_installed: false,
            official_ai: true,
            input: InputCapabilities {
                global_shortcut: true,
                haptics: true,
            },
            top_tabs: None,
        }
    }

    fn linux_system() -> System {
        System {
            app_icons: true,
            sync_on: true,
            updater: true,
            official_plugins: true,
            official_cli: true,
            ..System::default()
        }
    }

    fn windows_system() -> System {
        System {
            app_icons: true,
            sync_on: true,
            updater: true,
            official_plugins: true,
            official_ai: true,
            ..System::default()
        }
    }

    fn found_by_title(row: &Row, settings: &Settings, system: &System) -> bool {
        search_in(row.title, settings, system)
            .iter()
            .any(|hit| hit.id == row.id)
    }

    #[test]
    fn middle_click_autoscroll_sits_under_clicks_and_is_found_only_on_macos() {
        let r = row("shortcuts.middleClickAutoscroll");
        assert_eq!(
            (r.pane, r.section, r.title),
            (Pane::Shortcuts, "Clicks", "Middle-click autoscroll")
        );
        assert_eq!(
            (r.control, r.explained),
            (Control::Toggle("middleClickAutoscroll"), true)
        );
        assert!(
            r.description
                .ends_with("Takes effect after you quit and reopen Ardia.")
        );
        let place = |id: &str| ROWS.iter().position(|row| row.id == id);
        assert_eq!(
            place(r.id),
            place("shortcuts.mouseGestures").map(|at| at + 1)
        );
        let settings = Settings::default();
        let offered = ardia_state::platform::Platform::current().is_mac();
        for system in [mac_system(), linux_system(), windows_system()] {
            assert_eq!(r.available_in(&system), offered);
            assert_eq!(r.shown_in(&settings, &system), offered);
            for query in [
                "autoscroll",
                "middle click autoscroll",
                "auto scroll",
                "wheel click",
                "panning",
            ] {
                assert_eq!(
                    search_in(query, &settings, &system)
                        .iter()
                        .any(|hit| hit.id == r.id),
                    offered,
                    "{query}"
                );
            }
        }
        if offered {
            assert_eq!(
                search_in("autoscroll", &settings, &mac_system())
                    .first()
                    .map(|hit| hit.id),
                Some(r.id)
            );
        }
    }

    #[test]
    fn webkit_rows_are_searchable_on_macos_and_absent_elsewhere() {
        use ardia_state::settings::EngineMode;
        let mac = mac_system();
        let other = linux_system();
        let windows = windows_system();
        let webkit_rows: Vec<&Row> = ROWS
            .iter()
            .filter(|r| {
                matches!(
                    r.when,
                    When::WebKitOffered | When::AutomaticEngine | When::WebKitInUse
                )
            })
            .collect();
        assert!(webkit_rows.iter().any(|r| r.id == "general.engineMode"));
        assert!(webkit_rows.iter().any(|r| r.id == "advanced.pageEngine"));
        assert!(
            webkit_rows
                .iter()
                .any(|r| r.id == "advanced.webKitFraudWarnings")
        );
        for engine_mode in [
            EngineMode::Automatic,
            EngineMode::Chromium,
            EngineMode::Webkit,
        ] {
            let settings = Settings {
                engine_mode,
                ..Settings::default()
            };
            for r in &webkit_rows {
                assert!(
                    found_by_title(r, &settings, &mac),
                    "{} on macOS ({engine_mode:?})",
                    r.id
                );
                assert!(
                    !found_by_title(r, &settings, &other),
                    "{} on Linux/Windows ({engine_mode:?})",
                    r.id
                );
                assert!(!r.available_in(&other) && !r.shown_in(&settings, &other));
                assert!(
                    !found_by_title(r, &settings, &windows),
                    "{} on Windows",
                    r.id
                );
            }
            for query in ["webkit", "engine", "safari", "fairplay"] {
                assert!(
                    search_in(query, &settings, &other)
                        .iter()
                        .all(|hit| hit.available_in(&other)),
                    "{query}"
                );
            }
        }
        let chromium = Settings {
            engine_mode: EngineMode::Chromium,
            ..Settings::default()
        };
        let page_engine = row("advanced.pageEngine");
        assert!(!page_engine.shown_in(&chromium, &mac));
        assert!(page_engine.searchable_in(&chromium, &mac));
        assert!(!page_engine.searchable_in(&chromium, &other));
    }

    #[test]
    fn rows_for_mac_only_system_features_leave_linux_and_windows() {
        let settings = Settings::default();
        let mac = mac_system();
        for id in [
            "general.defaultBrowser",
            "general.openAtLogin",
            "tabs.littleArdiaShortcutFromAnyApp",
            "tabs.tabReorderHaptics",
            "automations.calendarAccess",
            "automations.meetingAlert",
            "automations.countdown",
            "automations.calendarPreview",
        ] {
            let r = row(id);
            assert!(found_by_title(r, &settings, &mac), "{id} on macOS");
            for other in [linux_system(), windows_system()] {
                assert!(!r.available_in(&other), "{id} {other:?}");
                assert!(!found_by_title(r, &settings, &other), "{id} {other:?}");
            }
        }
        let no_access = System {
            calendar: false,
            ..mac
        };
        let alert = row("automations.meetingAlert");
        assert!(!alert.shown_in(&settings, &no_access));
        assert!(alert.searchable_in(&settings, &no_access));
        let meeting_tabs = row("automations.groupMeetingTabs");
        assert!(meeting_tabs.shown_in(&settings, &mac));
        assert!(meeting_tabs.shown_in(&settings, &no_access));
        assert!(meeting_tabs.searchable_in(&settings, &no_access));
        for other in [linux_system(), windows_system()] {
            assert!(meeting_tabs.shown_in(&settings, &other), "{other:?}");
            assert!(found_by_title(meeting_tabs, &settings, &other), "{other:?}");
        }
        for system in [linux_system(), windows_system()] {
            for id in [
                "general.version",
                "general.autoUpdate",
                "appearance.appIcon",
            ] {
                assert!(
                    found_by_title(row(id), &settings, &system),
                    "{id} {system:?}"
                );
            }
        }
    }

    #[test]
    fn the_app_icon_row_names_where_this_platform_shows_the_icon_and_is_found_by_those_words() {
        let settings = Settings::default();
        let app_icon = row("appearance.appIcon");
        assert_eq!(app_icon.description, APP_ICON_PLACES);
        assert_eq!(
            APP_ICON_PLACES.contains("Dock"),
            ardia_state::platform::Platform::current().is_mac()
        );
        assert_eq!(
            APP_ICON_PLACES.contains("taskbar"),
            !ardia_state::platform::Platform::current().is_mac()
        );
        for system in [mac_system(), linux_system(), windows_system()] {
            for query in ["app icon", "dock icon", "taskbar icon", "window icon"] {
                assert!(
                    search_in(query, &settings, &system)
                        .iter()
                        .any(|hit| hit.id == app_icon.id),
                    "{query} {system:?}"
                );
            }
            assert!(app_icon.shown_in(&settings, &system), "{system:?}");
        }
        let without_choices = System {
            app_icons: false,
            ..windows_system()
        };
        assert!(!app_icon.available_in(&without_choices));
        for query in ["app icon", "taskbar icon"] {
            assert!(
                search_in(query, &settings, &without_choices)
                    .iter()
                    .all(|hit| hit.id != app_icon.id),
                "{query}"
            );
        }
    }

    #[test]
    fn the_winter_icon_tint_toggle_sits_under_the_app_icon_and_only_where_the_dock_icon_tints() {
        let settings = Settings::default();
        let tint = row("appearance.appIconTintWithTheme");
        assert_eq!(tint.control, Toggle("appIconTintWithTheme"));
        let position = |id: &str| ROWS.iter().position(|row| row.id == id).unwrap();
        assert_eq!(
            position("appearance.appIconTintWithTheme"),
            position("appearance.appIcon") + 1
        );
        let mac = ardia_state::platform::PlatformProfile::current()
            .capabilities
            .app_icon_tint();
        assert_eq!(tint.shown_in(&settings, &mac_system()), mac);
        let without_choices = System {
            app_icons: false,
            ..mac_system()
        };
        assert!(!tint.available_in(&without_choices));
        if mac {
            for query in ["dock icon color", "winter", "tint app icon"] {
                assert!(
                    search_in(query, &settings, &mac_system())
                        .iter()
                        .any(|hit| hit.id == tint.id),
                    "{query}"
                );
            }
        }
    }

    #[test]
    fn the_control_switch_stays_available_until_command_line_is_installed() {
        let on = Settings::default();
        let off = Settings {
            cli_control: false,
            ..Settings::default()
        };
        let control = row("advanced.programControl");
        let linux = linux_system();
        assert!(linux.official_cli);
        assert!(control.shown_in(&on, &linux));
        assert!(control.shown_in(&off, &linux));
        assert!(found_by_title(control, &off, &linux));
        let windows = windows_system();
        assert!(!windows.official_cli);
        assert!(control.shown_in(&off, &windows));
        let installed = System {
            official_cli_installed: true,
            ..linux
        };
        assert!(!control.shown_in(&on, &installed));
        assert!(!control.shown_in(&off, &installed));
        assert!(
            search_in("let programs control ardia", &off, &linux)
                .iter()
                .any(|hit| hit.id == "plugins.cli"),
            "searching for the old switch finds the Command Line plugin"
        );
    }

    #[test]
    fn the_control_pill_switch_lives_on_the_command_line_plugin_where_it_is_installed() {
        let settings = Settings::default();
        let pill = row("advanced.showCliPill");
        let installed = System {
            official_cli_installed: true,
            ..mac_system()
        };
        assert!(!pill.shown_in(&settings, &installed));
        assert!(!found_by_title(pill, &settings, &installed));
        for query in [
            "show the control pill",
            "control pill",
            "programs you let in",
        ] {
            let hits = search_in(query, &settings, &installed);
            assert!(hits.iter().any(|hit| hit.id == "plugins.cli"), "{query}");
            assert!(
                hits.iter().all(|hit| hit.id != "advanced.showCliPill"),
                "{query}"
            );
        }
        let windows = windows_system();
        assert!(pill.shown_in(&settings, &windows));
        assert!(find("advanced.compactCliPill").is_none());
        assert!(find("advanced.allowedPrograms").is_none());
        assert!(find("advanced.programs").is_none());
        let advanced: Vec<&str> = ROWS
            .iter()
            .filter(|row| row.pane == Pane::Advanced && row.shown_in(&settings, &installed))
            .filter(|row| row.section == "Automation")
            .map(|row| row.id)
            .collect();
        assert_eq!(advanced, ["advanced.automationRules"]);
    }

    #[test]
    fn the_old_chinese_control_switch_name_still_finds_the_command_line_plugin() {
        let settings = Settings::default();
        let installed = System {
            official_cli_installed: true,
            ..mac_system()
        };
        crate::i18n::with_locale(crate::i18n::Locale::SimplifiedChinese, || {
            for query in ["允许程序控制 Ardia", "显示控制胶囊"] {
                assert!(
                    search_in(query, &settings, &installed)
                        .iter()
                        .any(|hit| hit.id == "plugins.cli"),
                    "{query}"
                );
            }
        });
    }

    #[test]
    fn the_command_line_row_follows_its_own_plugin_entry() {
        let settings = Settings::default();
        let cli = row("plugins.cli");
        let ai = row("plugins.ai");
        assert!(found_by_title(cli, &settings, &linux_system()));
        assert!(!found_by_title(ai, &settings, &linux_system()));
        let windows = windows_system();
        assert!(windows.official_plugins);
        assert!(!found_by_title(cli, &settings, &windows));
        assert!(!cli.shown_in(&settings, &windows));
        assert!(found_by_title(ai, &settings, &windows));
    }

    #[test]
    fn mac_only_tab_controls_are_available_and_searchable_together() {
        let system = System::default();
        let settings = Settings::default();
        let mac = ardia_state::platform::Platform::current().is_mac();
        for id in [
            "tabs.videoUpscaling",
            "tabs.pipCaptions",
            "tabs.pipCaptionSize",
            "tabs.pipCaptionOpacity",
            "tabs.pipCaptionWeight",
            "tabs.pipCaptionPosition",
            "tabs.pipCaptionLines",
        ] {
            let control = row(id);
            assert_eq!(control.shown_in(&settings, &system), mac, "{id}");
            assert_eq!(found_by_title(control, &settings, &system), mac, "{id}");
        }
    }

    #[test]
    fn glass_rows_leave_search_where_liquid_glass_is_unavailable() {
        use ardia_state::settings::InterfaceStyle;
        let classic = Settings {
            interface_style: InterfaceStyle::Classic,
            ..Settings::default()
        };
        let system = mac_system();
        let ids = ["appearance.interfaceStyle", "appearance.glassTint"];
        crate::look::note_liquid_glass_available(true);
        for id in ids {
            assert!(found_by_title(row(id), &classic, &system), "{id}");
        }
        crate::look::note_liquid_glass_available(false);
        let hidden: Vec<bool> = ids
            .iter()
            .map(|id| found_by_title(row(id), &classic, &system))
            .collect();
        crate::look::note_liquid_glass_available(true);
        assert_eq!(hidden, [false, false]);
    }

    #[test]
    fn every_search_hit_is_available_and_shown_rows_have_a_place_on_their_pane() {
        use ardia_state::settings::{EngineMode, InterfaceStyle};
        let settings_cases = [
            Settings::default(),
            Settings {
                engine_mode: EngineMode::Chromium,
                interface_style: InterfaceStyle::Classic,
                memory_saver: false,
                minimalism_mode: true,
                ..Settings::default()
            },
            Settings {
                tab_layout: ardia_state::model::TabLayout::Top,
                separate_download_folders: true,
                ..Settings::default()
            },
        ];
        let systems = [
            mac_system(),
            linux_system(),
            windows_system(),
            System::default(),
        ];
        for glass in [true, false] {
            crate::look::note_liquid_glass_available(glass);
            for system in &systems {
                for settings in &settings_cases {
                    for r in ROWS {
                        let found = found_by_title(r, settings, system);
                        assert_eq!(
                            found,
                            r.searchable_in(settings, system),
                            "{} glass={glass} {system:?}",
                            r.id
                        );
                        if found {
                            assert!(r.available_in(system), "{} {system:?}", r.id);
                        }
                        if r.shown_in(settings, system) && r.pane != Pane::Automations {
                            assert!(
                                crate::settings::panes::block_index(settings, system, r.pane, r.id)
                                    .is_some(),
                                "{} is shown but has no block {system:?}",
                                r.id
                            );
                        }
                    }
                }
            }
        }
        crate::look::note_liquid_glass_available(true);
    }

    #[test]
    fn platform_key_labels_and_sync_section_search() {
        use ardia_state::shortcuts::Platform::{Linux, Mac, Windows};
        let quit = ASK_BEFORE
            .iter()
            .find(|(k, _)| *k == "warnBeforeQuitting")
            .expect("quit")
            .1;
        assert_eq!(keys_for(quit, Mac), "Quitting with ⌘Q");
        assert_eq!(keys_for(quit, Windows), "Quitting with Ctrl+Shift+Q");
        assert_eq!(keys_for(quit, Linux), "Quitting with Ctrl+Shift+Q");
        crate::i18n::with_locale(crate::i18n::Locale::SimplifiedChinese, || {
            let translated = crate::i18n::tr(quit);
            assert_eq!(keys_for(translated, Mac), "使用 ⌘Q 退出时");
            assert_eq!(keys_for(translated, Windows), "使用 Ctrl+Shift+Q 退出时");
            assert_eq!(keys_for(translated, Linux), "使用 Ctrl+Shift+Q 退出时");
        });
        assert_eq!(
            keys_for(row("tabs.ctrlTab").title, Linux),
            "Ctrl+Tab goes to"
        );
        assert_eq!(
            keys_for(row("profiles.profiles").description, Windows),
            "Pick one to edit it; drag to reorder. Alt+1–Alt+9 switch."
        );
        assert_eq!(
            keys_for(row("advanced.commandScrollZoom").title, Linux),
            "Zoom pages with Ctrl-scroll"
        );
        let labels = |items: &[(&str, &str)], p| {
            items
                .iter()
                .map(|(_, l)| keys_for(l, p))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(PEEK_WITH, Linux),
            ["Shift-click", "Alt-click", "Off"]
        );
        assert_eq!(
            labels(SPLIT_WITH, Windows),
            ["Alt+Shift-click", "Alt-click"]
        );

        let settings = Settings::default();
        let on = System {
            sync_on: true,
            ..System::default()
        };
        for (query, id) in [
            ("sync folder", "general.syncFolder"),
            ("what syncs", "general.whatSyncs"),
            ("devices", "general.syncDevices"),
        ] {
            assert_eq!(
                search_in(query, &settings, &on).first().map(|r| r.id),
                Some(id),
                "{query}"
            );
            let r = row(id);
            assert_eq!(r.needs, "Turn on Sync to use this");
            assert!(!r.shown_in(&settings, &System::default()));
            assert_eq!(
                crate::settings::panes::block_index(&settings, &on, Pane::General, id),
                crate::settings::panes::block_index(&settings, &on, Pane::General, "general.sync"),
            );
        }
        assert!(
            crate::settings::panes::plan(&settings, &on, Pane::General)
                .iter()
                .all(|p| !matches!(p, crate::settings::panes::Planned::Alone(r, _) if r.inside_sync_section()))
        );
    }

    const SHOWN_AS_IS: [&str; 8] = [
        "English",
        "简体中文",
        "AI",
        "Bitbucket",
        "Confluence",
        "GitHub",
        "Google Drive",
        "Notion",
    ];

    fn row_copy(row: &Row) -> Vec<&'static str> {
        let mut copy = vec![row.title, row.section, row.description, row.needs];
        match row.control {
            Control::Popup(_, options)
            | Control::Segmented(_, options)
            | Control::Checklist(options) => {
                copy.extend(options.iter().map(|(_, label)| *label));
            }
            Control::Cards(_, cards) => {
                copy.extend(
                    cards
                        .iter()
                        .flat_map(|(_, title, caption)| [*title, *caption]),
                );
            }
            Control::Button(label, _) => copy.push(label),
            _ => {}
        }
        copy.retain(|text| !text.is_empty() && !SHOWN_AS_IS.contains(text));
        copy
    }

    #[test]
    fn every_settings_row_reads_in_simplified_chinese() {
        let mut missing: Vec<String> = Pane::ALL
            .iter()
            .map(|pane| pane.title())
            .chain(ROWS.iter().flat_map(row_copy))
            .chain(
                [
                    MEMORY_SAVER,
                    BATTERY_SAVER,
                    AFTER_CLOSING_ACROSS,
                    COMMAND_BAR_PLACES,
                ]
                .into_iter()
                .flatten()
                .flat_map(|(_, title, caption)| [*title, *caption])
                .filter(|text| !text.is_empty()),
            )
            .filter(|text| {
                crate::i18n::lookup(crate::i18n::Locale::SimplifiedChinese, text).is_none()
            })
            .map(str::to_owned)
            .collect();
        missing.sort();
        missing.dedup();
        assert!(
            missing.is_empty(),
            "untranslated settings copy: {missing:#?}"
        );
    }

    #[test]
    fn panes_read_in_english_by_default_and_in_chinese_when_chosen() {
        let english: Vec<&str> = Pane::ALL.iter().map(|pane| pane.label()).collect();
        assert_eq!(
            english,
            [
                "General",
                "Profiles",
                "Tabs",
                "Appearance",
                "Automations",
                "Plugins",
                "Shortcuts",
                "Advanced"
            ]
        );
        let chinese: Vec<&str> =
            crate::i18n::with_locale(crate::i18n::Locale::SimplifiedChinese, || {
                Pane::ALL.iter().map(|pane| pane.label()).collect()
            });
        assert_eq!(
            chinese,
            [
                "通用",
                "个人资料",
                "标签页",
                "外观",
                "自动化",
                "插件",
                "快捷键",
                "高级"
            ]
        );
        assert_eq!(
            shown_keys("Open Ardia at login").as_ref(),
            "Open Ardia at login"
        );
    }

    #[test]
    fn chinese_queries_find_settings_when_simplified_chinese_is_on() {
        let settings = Settings::default();
        let system = mac_system();
        crate::i18n::with_locale(crate::i18n::Locale::SimplifiedChinese, || {
            let ids = |query: &str| -> Vec<&'static str> {
                search_in(query, &settings, &system)
                    .iter()
                    .map(|row| row.id)
                    .collect()
            };
            assert_eq!(ids("语言").first(), Some(&"general.language"));
            assert!(
                ids("下载").contains(&"general.downloadsFolder"),
                "{:?}",
                ids("下载")
            );
            assert!(ids("浏览器").contains(&"general.defaultBrowser"));
            assert!(ids("downloads").contains(&"general.downloadsFolder"));
            assert!(ids("language").contains(&"general.language"));
            let title = shown_keys(row("general.downloadsFolder").title);
            assert!(!match_ranges(&title, "下载").is_empty(), "{title}");
        });
    }

    #[test]
    fn english_search_ignores_chinese_translations() {
        let settings = Settings::default();
        let system = mac_system();
        let english: Vec<&str> = search_in("downloads", &settings, &system)
            .iter()
            .map(|row| row.id)
            .collect();
        let chinese: Vec<&str> =
            crate::i18n::with_locale(crate::i18n::Locale::SimplifiedChinese, || {
                search_in("downloads", &settings, &system)
                    .iter()
                    .map(|row| row.id)
                    .collect()
            });
        assert!(english.contains(&"general.downloadsFolder"));
        assert_eq!(english, chinese);
        assert!(search_in("下载", &settings, &system).is_empty());
    }
}
