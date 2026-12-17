#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(any(test, feature = "test-hooks"))]
pub mod conformance;
#[cfg(any(test, feature = "test-hooks"))]
pub mod mock;
pub mod popup;
pub mod window;

pub use window::{
    CallerApp, FrameOpError, HostWindowHandle, LogicalRect, WindowGeometry, WindowRole,
    WindowStateFlag, WindowStateFlags,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OsKind {
    Mac,
    Windows,
    Linux,
}

impl OsKind {
    pub const ALL: [Self; 3] = [Self::Mac, Self::Windows, Self::Linux];

    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }

    pub const fn is_mac(self) -> bool {
        matches!(self, Self::Mac)
    }

    pub const fn is_windows(self) -> bool {
        matches!(self, Self::Windows)
    }

    pub const fn is_linux(self) -> bool {
        matches!(self, Self::Linux)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum HostCapability {
    AppOwnsWindows = 1 << 0,
    QuitsWithLastWindow = 1 << 1,
    NativePopupMenus = 1 << 2,
    NeedsPageHoles = 1 << 3,
    CanSetWindowOrigin = 1 << 4,
    CanKeepOnTop = 1 << 5,
    CanJoinFullscreenSpaces = 1 << 6,
    CanHandoffCallerApp = 1 << 7,
    SupportsIcloudSync = 1 << 8,
    SupportsFolderSync = 1 << 9,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HostCapabilities {
    bits: u16,
}

impl HostCapabilities {
    pub const EMPTY: Self = Self { bits: 0 };

    pub const fn for_os(os: OsKind) -> Self {
        match os {
            OsKind::Mac => Self::EMPTY
                .with(HostCapability::NativePopupMenus, true)
                .with(HostCapability::CanSetWindowOrigin, true)
                .with(HostCapability::CanKeepOnTop, true)
                .with(HostCapability::CanJoinFullscreenSpaces, true)
                .with(HostCapability::CanHandoffCallerApp, true)
                .with(HostCapability::SupportsIcloudSync, true)
                .with(HostCapability::SupportsFolderSync, true),
            OsKind::Windows => Self::EMPTY
                .with(HostCapability::AppOwnsWindows, true)
                .with(HostCapability::QuitsWithLastWindow, true)
                .with(HostCapability::NeedsPageHoles, true)
                .with(HostCapability::CanSetWindowOrigin, true)
                .with(HostCapability::CanKeepOnTop, true)
                .with(HostCapability::SupportsFolderSync, true),
            OsKind::Linux => Self::EMPTY
                .with(HostCapability::AppOwnsWindows, true)
                .with(HostCapability::QuitsWithLastWindow, true)
                .with(HostCapability::NeedsPageHoles, true)
                .with(HostCapability::CanKeepOnTop, true)
                .with(HostCapability::SupportsFolderSync, true),
        }
    }

    pub const fn current() -> Self {
        Self::for_os(OsKind::current())
    }

    pub const fn contains(self, capability: HostCapability) -> bool {
        self.bits & (capability as u16) != 0
    }

    pub const fn with(self, capability: HostCapability, enabled: bool) -> Self {
        let mask = capability as u16;
        let bits = if enabled {
            self.bits | mask
        } else {
            self.bits & !mask
        };
        Self { bits }
    }

    pub const fn app_owns_windows(self) -> bool {
        self.contains(HostCapability::AppOwnsWindows)
    }

    pub const fn quits_with_last_window(self) -> bool {
        self.contains(HostCapability::QuitsWithLastWindow)
    }

    pub const fn native_popup_menus(self) -> bool {
        self.contains(HostCapability::NativePopupMenus)
    }

    pub const fn needs_page_holes(self) -> bool {
        self.contains(HostCapability::NeedsPageHoles)
    }

    pub const fn can_set_window_origin(self) -> bool {
        self.contains(HostCapability::CanSetWindowOrigin)
    }

    pub const fn can_keep_on_top(self) -> bool {
        self.contains(HostCapability::CanKeepOnTop)
    }

    pub const fn can_join_fullscreen_spaces(self) -> bool {
        self.contains(HostCapability::CanJoinFullscreenSpaces)
    }

    pub const fn can_handoff_caller_app(self) -> bool {
        self.contains(HostCapability::CanHandoffCallerApp)
    }

    pub const fn supports_icloud_sync(self) -> bool {
        self.contains(HostCapability::SupportsIcloudSync)
    }

    pub const fn supports_folder_sync(self) -> bool {
        self.contains(HostCapability::SupportsFolderSync)
    }
}

pub trait PlatformCapabilitiesProvider: Send + Sync {
    fn os(&self) -> OsKind;
    fn capabilities(&self) -> HostCapabilities;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NativePlatformCapabilities;

impl PlatformCapabilitiesProvider for NativePlatformCapabilities {
    fn os(&self) -> OsKind {
        native_os()
    }

    fn capabilities(&self) -> HostCapabilities {
        native_capabilities()
    }
}

pub fn native_capabilities_provider() -> NativePlatformCapabilities {
    NativePlatformCapabilities
}

fn native_os() -> OsKind {
    #[cfg(target_os = "macos")]
    {
        macos::os_kind()
    }
    #[cfg(target_os = "windows")]
    {
        windows::os_kind()
    }
    #[cfg(target_os = "linux")]
    {
        linux::os_kind()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        OsKind::current()
    }
}

fn native_capabilities() -> HostCapabilities {
    #[cfg(target_os = "macos")]
    {
        macos::capabilities()
    }
    #[cfg(target_os = "windows")]
    {
        windows::capabilities()
    }
    #[cfg(target_os = "linux")]
    {
        linux::capabilities()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        HostCapabilities::current()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{
        HostCapabilities, HostCapability, NativePlatformCapabilities, OsKind,
        PlatformCapabilitiesProvider, native_capabilities_provider,
    };

    #[test]
    fn os_kind_predicates_partition_all_desktops() {
        for os in OsKind::ALL {
            let count = usize::from(os.is_mac())
                + usize::from(os.is_windows())
                + usize::from(os.is_linux());
            assert_eq!(count, 1, "{os:?}");
        }
        assert!(OsKind::ALL.contains(&OsKind::current()));
    }

    #[test]
    fn host_capabilities_current_matches_for_os_current() {
        assert_eq!(
            HostCapabilities::current(),
            HostCapabilities::for_os(OsKind::current())
        );
        assert!(!HostCapabilities::EMPTY.contains(HostCapability::SupportsFolderSync));
        assert!(
            HostCapabilities::EMPTY
                .with(HostCapability::SupportsFolderSync, true)
                .supports_folder_sync()
        );
    }

    #[test]
    fn provider_trait_is_object_safe_and_thread_safe() {
        let provider: Arc<dyn PlatformCapabilitiesProvider> =
            Arc::new(native_capabilities_provider());
        assert_eq!(provider.os(), OsKind::current());
        assert_eq!(provider.capabilities(), HostCapabilities::current());
        let boxed: Box<dyn PlatformCapabilitiesProvider> = Box::new(NativePlatformCapabilities);
        assert_eq!(boxed.capabilities(), provider.capabilities());
    }
}
