use super::CONTRACT_API_VERSION;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum PluginCapability {
    Storage = 0,
    Theme = 1,
    Tabs = 2,
    Browser = 3,
    State = 4,
    Net = 5,
    Secrets = 6,
    Clipboard = 7,
    PrivateWindows = 8,
    Scripts = 9,
    Webview = 10,
    Chrome = 11,
    Shortcuts = 12,
    UiOverrides = 13,
    WindowRoot = 14,
    TabViewport = 15,
    Process = 16,
    Fs = 17,
    ArdiaData = 18,
    Engine = 19,
    Cdp = 20,
    Worker = 21,
    Extensions = 22,
    Programs = 23,
    FullAccess = 24,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CapabilityKind {
    AlwaysAvailable,
    BooleanFlag,
    ScopedList,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BlastRadius {
    Minimal,
    BrowserReadWrite,
    SensitiveData,
    PageAndNetwork,
    SystemControl,
}

impl BlastRadius {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::BrowserReadWrite => "browser_read_write",
            Self::SensitiveData => "sensitive_data",
            Self::PageAndNetwork => "page_and_network",
            Self::SystemControl => "system_control",
        }
    }
}

impl PluginCapability {
    pub const ALL: [Self; 25] = [
        Self::Storage,
        Self::Theme,
        Self::Tabs,
        Self::Browser,
        Self::State,
        Self::Net,
        Self::Secrets,
        Self::Clipboard,
        Self::PrivateWindows,
        Self::Scripts,
        Self::Webview,
        Self::Chrome,
        Self::Shortcuts,
        Self::UiOverrides,
        Self::WindowRoot,
        Self::TabViewport,
        Self::Process,
        Self::Fs,
        Self::ArdiaData,
        Self::Engine,
        Self::Cdp,
        Self::Worker,
        Self::Extensions,
        Self::Programs,
        Self::FullAccess,
    ];

    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Storage => "storage",
            Self::Theme => "theme",
            Self::Tabs => "tabs",
            Self::Browser => "browser",
            Self::State => "state",
            Self::Net => "net",
            Self::Secrets => "secrets",
            Self::Clipboard => "clipboard",
            Self::PrivateWindows => "privateWindows",
            Self::Scripts => "scripts",
            Self::Webview => "webview",
            Self::Chrome => "chrome",
            Self::Shortcuts => "shortcuts",
            Self::UiOverrides => "uiOverrides",
            Self::WindowRoot => "windowRoot",
            Self::TabViewport => "tabViewport",
            Self::Process => "process",
            Self::Fs => "fs",
            Self::ArdiaData => "ardiaData",
            Self::Engine => "engine",
            Self::Cdp => "cdp",
            Self::Worker => "worker",
            Self::Extensions => "extensions",
            Self::Programs => "programs",
            Self::FullAccess => "fullAccess",
        }
    }

    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|capability| capability.key() == key)
    }

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Storage => "Plugin Storage",
            Self::Theme => "Theme Tokens",
            Self::Tabs => "Tabs",
            Self::Browser => "Browser Control",
            Self::State => "Browser State",
            Self::Net => "Network",
            Self::Secrets => "Secrets Vault",
            Self::Clipboard => "Clipboard",
            Self::PrivateWindows => "Private Windows",
            Self::Scripts => "Page Scripts",
            Self::Webview => "WebView Origins",
            Self::Chrome => "Browser Chrome",
            Self::Shortcuts => "Keyboard Shortcuts",
            Self::UiOverrides => "UI Overrides",
            Self::WindowRoot => "Window Root",
            Self::TabViewport => "Tab Viewport",
            Self::Process => "Subprocesses",
            Self::Fs => "Filesystem",
            Self::ArdiaData => "Ardia Data",
            Self::Engine => "Engine Services",
            Self::Cdp => "CDP DevTools",
            Self::Worker => "Background Workers",
            Self::Extensions => "Browser Extensions",
            Self::Programs => "External Programs",
            Self::FullAccess => "Full Host Access",
        }
    }

    #[must_use]
    pub const fn kind(self) -> CapabilityKind {
        match self {
            Self::Storage | Self::Theme => CapabilityKind::AlwaysAvailable,
            Self::Process | Self::Fs | Self::Net | Self::Webview | Self::Scripts => {
                CapabilityKind::ScopedList
            }
            Self::Tabs
            | Self::Browser
            | Self::State
            | Self::Secrets
            | Self::Clipboard
            | Self::PrivateWindows
            | Self::Chrome
            | Self::Shortcuts
            | Self::UiOverrides
            | Self::WindowRoot
            | Self::TabViewport
            | Self::ArdiaData
            | Self::Engine
            | Self::Cdp
            | Self::Worker
            | Self::Extensions
            | Self::Programs
            | Self::FullAccess => CapabilityKind::BooleanFlag,
        }
    }

    #[must_use]
    pub const fn blast_radius(self) -> BlastRadius {
        match self {
            Self::Storage | Self::Theme => BlastRadius::Minimal,
            Self::Tabs
            | Self::Browser
            | Self::State
            | Self::Chrome
            | Self::Shortcuts
            | Self::TabViewport => BlastRadius::BrowserReadWrite,
            Self::Secrets | Self::Clipboard | Self::PrivateWindows | Self::ArdiaData => {
                BlastRadius::SensitiveData
            }
            Self::Net
            | Self::Scripts
            | Self::Webview
            | Self::UiOverrides
            | Self::WindowRoot
            | Self::Extensions
            | Self::Worker => BlastRadius::PageAndNetwork,
            Self::Process
            | Self::Fs
            | Self::Engine
            | Self::Cdp
            | Self::Programs
            | Self::FullAccess => BlastRadius::SystemControl,
        }
    }

    #[must_use]
    pub const fn implied_by_full_access(self) -> bool {
        matches!(
            self,
            Self::Storage
                | Self::Theme
                | Self::Tabs
                | Self::Browser
                | Self::State
                | Self::Net
                | Self::Secrets
                | Self::Clipboard
                | Self::Chrome
                | Self::Shortcuts
                | Self::UiOverrides
                | Self::WindowRoot
                | Self::TabViewport
                | Self::Process
                | Self::Fs
                | Self::ArdiaData
                | Self::Engine
                | Self::Cdp
                | Self::Worker
        )
    }

    #[must_use]
    pub(crate) const fn bit(self) -> u32 {
        1u32 << (self as u8)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PluginCapabilitySet(u32);

impl PluginCapabilitySet {
    #[must_use]
    pub const fn empty() -> Self {
        Self(0)
    }

    #[must_use]
    pub const fn always_available() -> Self {
        Self(PluginCapability::Storage.bit() | PluginCapability::Theme.bit())
    }

    #[must_use]
    pub const fn single(capability: PluginCapability) -> Self {
        Self(capability.bit())
    }

    #[must_use]
    pub const fn all() -> Self {
        let mut bits = 0u32;
        let mut index = 0usize;
        while index < PluginCapability::ALL.len() {
            bits |= 1u32 << index;
            index += 1;
        }
        Self(bits)
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[must_use]
    pub const fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    #[must_use]
    pub const fn contains(self, capability: PluginCapability) -> bool {
        (self.0 & capability.bit()) != 0
    }

    #[must_use]
    pub const fn contains_all(self, required: Self) -> bool {
        (self.0 & required.0) == required.0
    }

    pub const fn insert(&mut self, capability: PluginCapability) -> bool {
        let bit = capability.bit();
        let added = (self.0 & bit) == 0;
        self.0 |= bit;
        added
    }

    pub const fn remove(&mut self, capability: PluginCapability) -> bool {
        let bit = capability.bit();
        let removed = (self.0 & bit) != 0;
        self.0 &= !bit;
        removed
    }

    #[must_use]
    pub const fn with(mut self, capability: PluginCapability) -> Self {
        self.0 |= capability.bit();
        self
    }

    #[must_use]
    pub const fn without(mut self, capability: PluginCapability) -> Self {
        self.0 &= !capability.bit();
        self
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    #[must_use]
    pub const fn difference(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    #[must_use]
    pub const fn expand_implied(self) -> Self {
        let mut expanded = self.union(Self::always_available());
        if expanded.contains(PluginCapability::FullAccess) {
            let mut index = 0usize;
            while index < PluginCapability::ALL.len() {
                let capability = match index {
                    0 => PluginCapability::Storage,
                    1 => PluginCapability::Theme,
                    2 => PluginCapability::Tabs,
                    3 => PluginCapability::Browser,
                    4 => PluginCapability::State,
                    5 => PluginCapability::Net,
                    6 => PluginCapability::Secrets,
                    7 => PluginCapability::Clipboard,
                    8 => PluginCapability::PrivateWindows,
                    9 => PluginCapability::Scripts,
                    10 => PluginCapability::Webview,
                    11 => PluginCapability::Chrome,
                    12 => PluginCapability::Shortcuts,
                    13 => PluginCapability::UiOverrides,
                    14 => PluginCapability::WindowRoot,
                    15 => PluginCapability::TabViewport,
                    16 => PluginCapability::Process,
                    17 => PluginCapability::Fs,
                    18 => PluginCapability::ArdiaData,
                    19 => PluginCapability::Engine,
                    20 => PluginCapability::Cdp,
                    21 => PluginCapability::Worker,
                    22 => PluginCapability::Extensions,
                    23 => PluginCapability::Programs,
                    _ => PluginCapability::FullAccess,
                };
                if capability.implied_by_full_access() {
                    expanded = expanded.with(capability);
                }
                index += 1;
            }
        }
        expanded
    }

    pub fn iter(self) -> impl Iterator<Item = PluginCapability> {
        PluginCapability::ALL
            .into_iter()
            .filter(move |&capability| self.contains(capability))
    }
}

impl FromIterator<PluginCapability> for PluginCapabilitySet {
    fn from_iter<T: IntoIterator<Item = PluginCapability>>(iter: T) -> Self {
        let mut set = Self::empty();
        for capability in iter {
            set.insert(capability);
        }
        set
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PermissionScope {
    Storage,
    Theme,
    TabsRead,
    TabsWrite,
    TabsLayout,
    PrivateTabs,
    BookmarksRead,
    HistoryRead,
    SpacesRead,
    BrowserStateRead,
    Network,
    Secrets,
    Clipboard,
    Chrome,
    ChromeOverride,
    WindowManagement,
    DevTools,
    Subprocess,
    FileSystem,
    EngineServices,
}

#[must_use]
pub const fn required_capabilities(scope: PermissionScope) -> PluginCapabilitySet {
    match scope {
        PermissionScope::Storage => PluginCapabilitySet::single(PluginCapability::Storage),
        PermissionScope::Theme => PluginCapabilitySet::single(PluginCapability::Theme),
        PermissionScope::TabsRead | PermissionScope::TabsWrite | PermissionScope::TabsLayout => {
            PluginCapabilitySet::single(PluginCapability::Tabs)
        }
        PermissionScope::PrivateTabs => PluginCapabilitySet::single(PluginCapability::Tabs)
            .with(PluginCapability::PrivateWindows),
        PermissionScope::BookmarksRead
        | PermissionScope::HistoryRead
        | PermissionScope::WindowManagement => {
            PluginCapabilitySet::single(PluginCapability::Browser)
        }
        PermissionScope::SpacesRead | PermissionScope::BrowserStateRead => {
            PluginCapabilitySet::single(PluginCapability::State)
        }
        PermissionScope::Network => PluginCapabilitySet::single(PluginCapability::Net),
        PermissionScope::Secrets => PluginCapabilitySet::single(PluginCapability::Secrets),
        PermissionScope::Clipboard => PluginCapabilitySet::single(PluginCapability::Clipboard),
        PermissionScope::Chrome => PluginCapabilitySet::single(PluginCapability::Chrome),
        PermissionScope::ChromeOverride => PluginCapabilitySet::single(PluginCapability::Chrome)
            .with(PluginCapability::UiOverrides),
        PermissionScope::DevTools => PluginCapabilitySet::single(PluginCapability::Cdp),
        PermissionScope::Subprocess => PluginCapabilitySet::single(PluginCapability::Process),
        PermissionScope::FileSystem => PluginCapabilitySet::single(PluginCapability::Fs),
        PermissionScope::EngineServices => PluginCapabilitySet::single(PluginCapability::Engine),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestCapabilities {
    pub api_version: u32,
    pub declared: PluginCapabilitySet,
    pub net_hosts: Vec<String>,
    pub fs_paths: Vec<String>,
    pub process_commands: Vec<String>,
    pub webview_origins: Vec<String>,
    pub script_patterns: Vec<String>,
}

impl Default for ManifestCapabilities {
    fn default() -> Self {
        Self::new(PluginCapabilitySet::empty())
    }
}

impl ManifestCapabilities {
    #[must_use]
    pub fn new(declared: PluginCapabilitySet) -> Self {
        Self {
            api_version: CONTRACT_API_VERSION,
            declared,
            net_hosts: Vec::new(),
            fs_paths: Vec::new(),
            process_commands: Vec::new(),
            webview_origins: Vec::new(),
            script_patterns: Vec::new(),
        }
    }

    #[must_use]
    pub const fn with_api_version(mut self, api_version: u32) -> Self {
        self.api_version = api_version;
        self
    }

    #[must_use]
    pub const fn effective_capabilities(&self) -> PluginCapabilitySet {
        self.declared.expand_implied()
    }

    #[must_use]
    pub const fn has(&self, capability: PluginCapability) -> bool {
        self.effective_capabilities().contains(capability)
    }

    #[must_use]
    pub fn highest_blast_radius(&self) -> BlastRadius {
        self.effective_capabilities()
            .iter()
            .map(PluginCapability::blast_radius)
            .max()
            .unwrap_or(BlastRadius::Minimal)
    }
}
