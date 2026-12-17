pub use ardia_state::platform::{
    ChromeBackground, ChromeProfile, FloatingWindowKind, InputBehavior, Platform,
    PlatformCapabilities, PlatformProfile,
};
pub use ardia_state::platform_copy::PlatformCopy;
use gpui::{App, Global, WindowBackgroundAppearance, WindowKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ActivePlatform(pub Platform);

impl Default for ActivePlatform {
    fn default() -> Self {
        Self(Platform::current())
    }
}

impl Global for ActivePlatform {}

pub fn current(cx: &App) -> Platform {
    cx.try_global::<ActivePlatform>()
        .map_or_else(Platform::current, |active| active.0)
}

pub fn set(platform: Platform, cx: &mut App) {
    cx.set_global(ActivePlatform(platform));
}

pub fn profile(cx: &App) -> PlatformProfile {
    PlatformProfile::for_os(current(cx))
}

pub fn capabilities(cx: &App) -> PlatformCapabilities {
    profile(cx).capabilities
}

pub fn copy(cx: &App) -> PlatformCopy {
    PlatformCopy::for_os(current(cx))
}

pub const fn chrome_background_for(platform: Platform) -> WindowBackgroundAppearance {
    match PlatformProfile::for_os(platform).chrome.chrome_background {
        ChromeBackground::LiquidGlass => WindowBackgroundAppearance::LiquidGlass,
        ChromeBackground::Opaque => WindowBackgroundAppearance::Opaque,
    }
}

pub const fn floating_kind_for(platform: Platform) -> WindowKind {
    match PlatformProfile::for_os(platform).chrome.floating_kind {
        FloatingWindowKind::Floating => WindowKind::Floating,
        FloatingWindowKind::Normal => WindowKind::Normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn active_platform_defaults_to_host_and_can_be_switched_per_app(cx: &mut TestAppContext) {
        assert_eq!(cx.read(current), Platform::current());
        for os in Platform::ALL {
            cx.update(|cx| set(os, cx));
            assert_eq!(cx.read(current), os);
            assert_eq!(cx.read(profile), PlatformProfile::for_os(os));
            assert_eq!(cx.read(capabilities), PlatformCapabilities::for_os(os));
            assert_eq!(cx.read(copy), PlatformCopy::for_os(os));
        }
    }

    #[gpui::test]
    fn browser_routes_undo_and_redo_on_the_selected_platform(cx: &mut TestAppContext) {
        let browser = crate::tests::support::Browser::open(cx);
        for platform in Platform::ALL {
            cx.update(|cx| set(platform, cx));
            for id in ["std:undo:", "std:redo:"] {
                browser.host.take_calls();
                browser.run(cx, id);
                let forwarded = browser.host.take_calls().into_iter().any(|call| {
                    matches!(call, crate::mock::HostCall::AppCommand { command, .. } if command == id)
                });
                assert_eq!(forwarded, !platform.is_mac(), "{platform:?} {id}");
            }
        }
    }
}
