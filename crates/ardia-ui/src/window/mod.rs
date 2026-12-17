mod agent_mark;
pub mod backdrop;
pub mod backdrop_fallback;
pub mod browser_window;
pub mod caption_buttons;
pub mod capture;
mod card_change;
pub mod chrome;
pub mod chrome_look;
pub mod client_frame;
pub mod command_home;
pub mod commands;
mod control_pill_hide;
pub mod dock_motion;
pub mod dock_rails;
pub mod extension_new_tab_keys;
pub mod forget;
pub mod fresh_tab;
pub mod frozen_page;
pub mod full_screen_restore;
pub mod hover_hold;
pub mod layout;
pub mod leaving_key;
pub mod motion;
pub mod native_views;
pub mod new_tab_linger;
pub mod ntp_reveal;
pub mod page_full_screen;
pub mod page_overlays;
pub mod panes;
pub mod parts;
pub mod peek_stage;
pub mod place_at;
pub mod preview_hooks;
pub mod profile_pager;
pub mod retiring_page;
pub mod saved_frame;
pub mod sidebar_peek;
pub mod slide_frames;
pub mod swipe_overlay;
pub mod swipe_tracker;
pub mod switch_hold;
pub mod viewport_devtools;
pub mod viewport_focus;
pub mod viewport_release;
pub mod viewports;

use std::collections::HashMap;

use ardia_state::WindowId;
use ardia_state::model::Frame;
use gpui::{
    App, Bounds, ExternalWindowHandle, Global, Pixels, Point, Size, TitlebarOptions,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowOptions, point, px, size,
};

use crate::window::browser_window::BrowserWindowView;

pub const DEFAULT_SIZE: [f32; 2] = [1280.0, 820.0];
pub const MIN_HEIGHT: f32 = 400.0;

#[derive(Default)]
pub struct WindowRegistry {
    browsers: HashMap<WindowId, WindowHandle<BrowserWindowView>>,
}

impl Global for WindowRegistry {}

impl WindowRegistry {
    pub fn insert(window: WindowId, handle: WindowHandle<BrowserWindowView>, cx: &mut App) {
        cx.default_global::<WindowRegistry>()
            .browsers
            .insert(window, handle);
    }

    pub fn remove(window: &WindowId, cx: &mut App) {
        if let Some(registry) = cx.try_global::<WindowRegistry>()
            && registry.browsers.contains_key(window)
        {
            cx.global_mut::<WindowRegistry>().browsers.remove(window);
        }
    }

    pub fn get(window: &WindowId, cx: &App) -> Option<WindowHandle<BrowserWindowView>> {
        cx.try_global::<WindowRegistry>()
            .and_then(|registry| registry.browsers.get(window).copied())
    }
}

pub fn frame_bounds(frame: Option<&Frame>, fallback: [f32; 2], cx: &App) -> Bounds<Pixels> {
    match frame.filter(|frame| frame.is_valid()) {
        Some(frame) => Bounds {
            origin: point(px(frame.x as f32), px(frame.y as f32)),
            size: size(px(frame.width as f32), px(frame.height as f32)),
        },
        None => Bounds::centered(None, size(px(fallback[0]), px(fallback[1])), cx),
    }
}

pub const FLATPAK_ID_ENV: &str = "FLATPAK_ID";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowClass {
    Main,
    Little,
    Settings,
    Import,
}

impl WindowClass {
    pub const ALL: [WindowClass; 4] = [
        WindowClass::Main,
        WindowClass::Little,
        WindowClass::Settings,
        WindowClass::Import,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            WindowClass::Main => "ardia",
            WindowClass::Little => "ardia-little",
            WindowClass::Settings => "ardia-settings",
            WindowClass::Import => "ardia-import",
        }
    }

    pub fn app_id_in(self, flatpak_id: Option<&str>) -> String {
        match (self, sandbox_app_id(flatpak_id)) {
            (WindowClass::Main, Some(id)) => id.to_owned(),
            _ => self.name().to_owned(),
        }
    }

    pub fn app_id(self) -> String {
        self.app_id_in(std::env::var(FLATPAK_ID_ENV).ok().as_deref())
    }
}

pub fn sandbox_app_id(flatpak_id: Option<&str>) -> Option<&str> {
    flatpak_id.filter(|id| {
        !id.is_empty()
            && id.len() <= 255
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    })
}

pub fn main_app_id(flatpak_id: Option<&str>) -> String {
    WindowClass::Main.app_id_in(flatpak_id)
}

pub struct WindowSpec {
    pub bounds: Bounds<Pixels>,
    pub class: WindowClass,
    pub title: &'static str,
    pub lights: Point<Pixels>,
    pub min: Size<Pixels>,
    pub background: bool,
    pub host_window: Option<ExternalWindowHandle>,
    pub resizable: bool,
    pub deep_color: bool,
}

pub const BACKGROUND_ENV: &str = "ARDIA_BACKGROUND";

pub fn hidden_instance(value: Option<&str>) -> bool {
    value == Some("1")
}

pub fn keeps_key_look() -> bool {
    hidden_instance(std::env::var(BACKGROUND_ENV).ok().as_deref())
}

#[derive(Default)]
pub struct ThemeKeyLookHold {
    count: usize,
}

impl Global for ThemeKeyLookHold {}

pub fn holding_theme_key_look(cx: &App) -> bool {
    cx.try_global::<ThemeKeyLookHold>()
        .is_some_and(|hold| hold.count > 0)
}

pub fn set_theme_key_look_hold(active: bool, held: &mut bool, cx: &mut App) {
    if *held == active {
        return;
    }
    *held = active;
    let count = cx.try_global::<ThemeKeyLookHold>().map_or(0, |h| h.count);
    let next = if active {
        count.saturating_add(1)
    } else {
        count.saturating_sub(1)
    };
    cx.set_global(ThemeKeyLookHold { count: next });
}

pub fn looks_active(window: &gpui::Window) -> bool {
    window.is_window_active() || keeps_key_look()
}

pub fn looks_active_in(window: &gpui::Window, cx: &App) -> bool {
    looks_active(window) || holding_theme_key_look(cx)
}

pub const fn chrome_background() -> WindowBackgroundAppearance {
    if cfg!(target_os = "macos") {
        WindowBackgroundAppearance::LiquidGlass
    } else {
        WindowBackgroundAppearance::Opaque
    }
}

pub const fn floating_kind() -> gpui::WindowKind {
    floating_kind_on(ardia_state::shortcuts::Platform::current())
}

pub const fn floating_kind_on(platform: ardia_state::shortcuts::Platform) -> gpui::WindowKind {
    match platform {
        ardia_state::shortcuts::Platform::Linux => gpui::WindowKind::Floating,
        ardia_state::shortcuts::Platform::Mac | ardia_state::shortcuts::Platform::Windows => {
            gpui::WindowKind::Normal
        }
    }
}

pub const WAYLAND_COMPOSITOR: &str = "Wayland";

pub fn little_ardia_kind(child_popup: bool, cx: &App) -> gpui::WindowKind {
    little_ardia_kind_on(
        ardia_state::shortcuts::Platform::current(),
        cx.compositor_name() == WAYLAND_COMPOSITOR,
        child_popup,
    )
}

pub const fn little_ardia_kind_on(
    platform: ardia_state::shortcuts::Platform,
    wayland: bool,
    child_popup: bool,
) -> gpui::WindowKind {
    match platform {
        ardia_state::shortcuts::Platform::Linux if wayland || child_popup => {
            gpui::WindowKind::Floating
        }
        _ => gpui::WindowKind::Normal,
    }
}

pub fn offers_keep_on_top_button(cx: &App) -> bool {
    offers_keep_on_top_button_on(
        ardia_state::shortcuts::Platform::current(),
        cx.compositor_name() == WAYLAND_COMPOSITOR,
    )
}

pub const fn offers_keep_on_top_button_on(
    platform: ardia_state::shortcuts::Platform,
    wayland: bool,
) -> bool {
    match platform {
        ardia_state::shortcuts::Platform::Mac => false,
        ardia_state::shortcuts::Platform::Windows => true,
        ardia_state::shortcuts::Platform::Linux => !wayland,
    }
}

pub fn window_options(spec: WindowSpec) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(spec.bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(spec.title.into()),
            appears_transparent: true,
            traffic_light_position: Some(spec.lights),
        }),
        window_background: chrome_background(),
        focus: !spec.background,
        show: true,
        is_resizable: spec.resizable,
        window_min_size: Some(spec.min),
        use_display_p3: false,
        deep_color: spec.deep_color,
        keeps_key_appearance: keeps_key_look(),
        app_id: Some(spec.class.app_id()),
        host_window: spec.host_window,
        ..WindowOptions::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(class: WindowClass) -> WindowSpec {
        WindowSpec {
            bounds: Bounds::default(),
            class,
            title: "Ardia",
            lights: point(px(18.), px(23.)),
            min: size(px(500.), px(400.)),
            background: false,
            host_window: None,
            resizable: true,
            deep_color: false,
        }
    }

    #[test]
    fn windows_advertise_the_desktop_entry_their_package_installs() {
        assert_eq!(
            WindowClass::ALL.map(|class| class.app_id_in(None)),
            ["ardia", "ardia-little", "ardia-settings", "ardia-import"],
        );
        assert_eq!(
            WindowClass::ALL.map(|class| class.app_id_in(Some("dev.ardia.Ardia"))),
            [
                "dev.ardia.Ardia",
                "ardia-little",
                "ardia-settings",
                "ardia-import"
            ],
        );
        for unsafe_id in [Some(""), Some("a b;rm"), Some("../x"), None] {
            assert_eq!(main_app_id(unsafe_id), "ardia");
        }
        assert_eq!(main_app_id(Some(&"a".repeat(256))), "ardia");
    }

    #[test]
    fn floating_windows_use_each_desktops_own_way_to_stay_in_front() {
        use ardia_state::shortcuts::Platform;
        assert_eq!(
            floating_kind_on(Platform::Linux),
            gpui::WindowKind::Floating
        );
        assert_eq!(floating_kind_on(Platform::Mac), gpui::WindowKind::Normal);
        assert_eq!(
            floating_kind_on(Platform::Windows),
            gpui::WindowKind::Normal
        );
        assert_eq!(floating_kind(), floating_kind_on(Platform::current()));
    }

    #[test]
    fn little_ardia_is_a_regular_window_that_keep_on_top_can_pin_and_its_popups_are_its_dialogs() {
        use Platform::{Linux, Mac, Windows};
        use ardia_state::shortcuts::Platform;
        use gpui::WindowKind::{Floating, Normal};
        assert_eq!(little_ardia_kind_on(Linux, false, false), Normal);
        assert_eq!(
            little_ardia_kind_on(Linux, false, true),
            Floating,
            "an extension or page popup opened from Little Ardia on X11 is a dialog of the window in front, so it never opens behind Little Ardia"
        );
        assert_eq!(little_ardia_kind_on(Linux, true, false), Floating);
        assert_eq!(little_ardia_kind_on(Linux, true, true), Floating);
        for platform in [Mac, Windows] {
            for wayland in [false, true] {
                for child_popup in [false, true] {
                    assert_eq!(
                        little_ardia_kind_on(platform, wayland, child_popup),
                        Normal,
                        "{platform:?}"
                    );
                }
            }
        }
        assert!(offers_keep_on_top_button_on(Windows, false));
        assert!(offers_keep_on_top_button_on(Linux, false));
        assert!(
            !offers_keep_on_top_button_on(Linux, true),
            "Wayland has no protocol to keep a window above other apps"
        );
        assert!(
            !offers_keep_on_top_button_on(Mac, false),
            "the Mac keeps Keep Window on Top in its Window menu"
        );
    }

    #[test]
    fn window_options_carry_their_window_class_as_the_app_id() {
        for class in WindowClass::ALL {
            let app_id = window_options(spec(class)).app_id;
            assert_eq!(app_id, Some(class.app_id()), "{class:?}");
            assert_ne!(app_id.as_deref(), Some("dev.ardia.browser"), "{class:?}");
        }
    }

    #[gpui::test]
    #[cfg(target_os = "macos")]
    fn browser_windows_enable_deep_color_only_for_the_new_tab_glow(cx: &mut gpui::TestAppContext) {
        use crate::host::UiHost;
        let browser = crate::tests::support::Browser::open(cx);
        let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
        visual.run_until_parked();
        assert!(
            !visual.window_deep_color(),
            "a browser window on a normal page stays eight-bit"
        );
        let first_tab = browser.active();
        browser.host.dispatch(ardia_state::Action::NewTab {
            window: browser.window.clone(),
            tab: ardia_state::NewTab {
                url: None,
                ..ardia_state::NewTab::default()
            },
        });
        visual.run_until_parked();
        assert!(
            visual.window_deep_color(),
            "a fresh new tab page switches the window to deep color for its glow"
        );
        browser
            .host
            .dispatch(ardia_state::Action::ActivateTab { tab: first_tab });
        visual.run_until_parked();
        visual
            .executor()
            .advance_clock(crate::window::new_tab_linger::LINGER * 2);
        visual.run_until_parked();
        assert!(
            !visual.window_deep_color(),
            "leaving the glowing new tab page drops back to eight-bit once nothing glows"
        );
        browser.host.dispatch(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("newTabOpens", "commandBar"),
            from_sync: false,
        });
        browser.host.dispatch(ardia_state::Action::NewTab {
            window: browser.window.clone(),
            tab: ardia_state::NewTab {
                url: None,
                ..ardia_state::NewTab::default()
            },
        });
        visual.run_until_parked();
        assert!(
            !visual.window_deep_color(),
            "an empty tab under the Command Bar paints no glow, so it stays eight-bit"
        );
        let little = browser
            .host
            .open_window(ardia_state::windows::WindowKind::LittleArdia, None)
            .expect("a Little Ardia window");
        let shared: std::sync::Arc<dyn crate::UiHost> = browser.host;
        let little = cx
            .update(|cx| {
                crate::open_little_ardia_window(
                    shared.clone(),
                    crate::OpenWindowTarget {
                        window_id: little,
                        ..crate::OpenWindowTarget::default()
                    },
                    cx,
                )
            })
            .expect("Little Ardia opens");
        let mut visual = gpui::VisualTestContext::from_window(little, cx);
        assert!(
            !visual.window_deep_color(),
            "a Little Ardia window stays eight-bit"
        );
        let settings = cx
            .update(|cx| crate::open_settings_window(shared, cx))
            .expect("settings open");
        let mut visual = gpui::VisualTestContext::from_window(settings, cx);
        assert!(
            !visual.window_deep_color(),
            "the settings window stays eight-bit"
        );
    }

    #[test]
    fn only_hidden_instances_keep_the_key_look() {
        assert!(hidden_instance(Some("1")));
        assert!(!hidden_instance(Some("0")));
        assert!(!hidden_instance(None));
    }
}
