#[cfg(feature = "dev-dylib")]
extern crate ardia_dev_dylib as _;
pub mod alert;
pub mod bookmarks_bar;
pub mod chrome_slots;
mod chrome_surfaces;
pub mod click_chain;
pub mod content;
pub mod file_prompt;
pub mod host;
pub mod host_data;
pub mod i18n;
pub mod icon_picker;
pub mod import;
pub mod keybindings;
pub mod launch_frames;
pub mod little_ardia;
pub mod little_search;
pub mod live;
pub mod look;
pub mod media;
pub mod mock;
pub mod msg;
pub mod native_popover;
pub mod ntp;
pub mod omnibox;
pub mod onboarding;
pub mod pages;
pub mod platform;
pub use ardia_state::platform_copy;
pub mod plugins;
pub mod popovers;
pub mod press_telemetry;
pub mod primitives;
pub mod profiled;
pub mod profiles;
pub mod report;
pub mod scale;
pub mod settings;
pub mod shell_widgets;
pub mod sidebar;
pub mod site;
pub mod store_link;
pub mod swipe_pager;
pub mod switch_tab;
pub mod sync_api;
pub mod theme_editor;
pub mod updater_types;
pub mod window;
pub mod window_health;
pub mod winter_icon;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use anyhow::Context as _;
use ardia_state::windows::WindowKind;
use gpui::{AnyWindowHandle, App, AppContext, px, size};
use press_telemetry::dead_click::{self, Surface};

pub use alert::prompt_text;
pub use host::{
    AboutInfo, AppIconChoice, ArcThemeChoice, ClearBrowsingData, Confirmation, DevToolsPanel,
    DevToolsTool, DownloadSettings, HostCommand, HostTabView, LoginItemState, NativeMenuItem,
    OnboardingRecord, OnboardingSystem, OnboardingSystemChoice, OpenWindowTarget, PageCommand,
    PluginRow, ProfileFlagKind, ProfileFlags, TextPrompt, ThemePresetEvent, UiHost,
    UtilityWindowKind, WindowCorner, bind_global_keybindings, prompt_confirmation,
};
pub use mock::{HostCall, MockUiHost};
pub use pages::InternalPage;
pub use pages::reader::ReaderStatus;
pub use window::browser_window::BrowserWindowView;

pub fn trim_memory_caches(
    aggressive: bool,
    active_tabs: &std::collections::HashSet<ardia_state::TabId>,
    active_profiles: &std::collections::HashSet<ardia_state::ProfileId>,
) -> usize {
    primitives::favicon::trim_caches(aggressive, active_tabs)
        + winter_icon::trim_caches(aggressive)
        + sidebar::trim_page_snapshots(active_profiles)
}

#[cfg(target_os = "macos")]
use gpui_macos as _;

pub fn open_browser_window(
    host: Arc<dyn UiHost>,
    target: OpenWindowTarget,
    cx: &mut App,
) -> anyhow::Result<AnyWindowHandle> {
    let state = host.store().snapshot();
    let browser = state
        .window(target.window_id.as_str())
        .with_context(|| format!("there is no window {}", target.window_id))?;
    anyhow::ensure!(
        matches!(browser.kind, WindowKind::Main | WindowKind::Incognito),
        "window {} is not a browser window",
        target.window_id
    );
    let mut browser = Arc::clone(browser);
    if window::saved_frame::APP_SAVES_FRAMES {
        window::saved_frame::place_like_last(&host, &state, &mut browser);
    }
    let inset = state.page_frame_inset_in(target.window_id.as_str(), browser.is_full_screen());
    let lights = primitives::theme_bridge::traffic_light_origin(
        ardia_theme::layout::lights::center(inset, state.settings.compact_toolbar),
    );
    let bounds = window::frame_bounds(browser.frame.as_ref(), window::DEFAULT_SIZE, cx);
    let mut options = window::window_options(window::WindowSpec {
        bounds,
        class: window::WindowClass::Main,
        title: "Ardia",
        lights,
        min: size(
            px(ardia_theme::layout::MIN_WINDOW_WIDTH),
            px(window::MIN_HEIGHT),
        ),
        background: target.background,
        host_window: target.host_window,
        resizable: true,
        deep_color: false,
    });
    options.window_decorations = Some(window::client_frame::wanted_decorations(
        state.settings.window_buttons,
    ));
    if window::saved_frame::APP_SAVES_FRAMES {
        window::saved_frame::restore(&mut options, &browser, cx);
    }
    let regular = browser.kind == WindowKind::Main && !browser.profile_id.is_incognito();
    let id = target.window_id.clone();
    let view_host = Arc::clone(&host);
    let handle = cx.open_window(options, move |window, cx| {
        if regular {
            profiled::watch_main_window(id.as_str(), window, cx);
        }
        crate::window_health::watch_frames(window);
        dead_click::watch(
            window,
            Some(view_host.store()),
            Surface::Browser(id.clone()),
        );
        launch_frames::watch_first_window(window, Arc::downgrade(&view_host));
        launch_frames::watch_journey_frames(window);
        cx.new(|cx| {
            if window::saved_frame::APP_SAVES_FRAMES {
                window::saved_frame::watch(Arc::clone(&view_host), id.clone(), window, cx);
            }
            BrowserWindowView::new(view_host, id, window, cx)
        })
    })?;
    window::WindowRegistry::insert(target.window_id.clone(), handle, cx);
    host.register_gpui_window(target.window_id, handle.into());
    Ok(handle.into())
}

pub fn open_little_ardia_window(
    host: Arc<dyn UiHost>,
    target: OpenWindowTarget,
    cx: &mut App,
) -> anyhow::Result<AnyWindowHandle> {
    let state = host.store().snapshot();
    let little = state
        .window(target.window_id.as_str())
        .with_context(|| format!("there is no window {}", target.window_id))?;
    anyhow::ensure!(
        little.kind == WindowKind::LittleArdia,
        "window {} is not a Little Ardia window",
        target.window_id
    );
    let visible = cx
        .primary_display()
        .map(|display| {
            let bounds = display.bounds();
            [f32::from(bounds.size.width), f32::from(bounds.size.height)]
        })
        .unwrap_or([1512.0, 949.0]);
    let size_points = little_ardia::little_bounds(state.settings.little_ardia_size, visible);
    if !little.frame.as_ref().is_some_and(|frame| frame.is_valid())
        && little_ardia::fits_below_saved(size_points, state.settings.little_ardia_size)
    {
        ardia_telemetry::counts::count("little_ardia_fits_below_saved_size");
    }
    let bounds = window::frame_bounds(little.frame.as_ref(), size_points, cx);
    let mut options = window::window_options(window::WindowSpec {
        bounds,
        class: window::WindowClass::Little,
        title: little_ardia::WINDOW_TITLE,
        lights: primitives::theme_bridge::traffic_light_origin(
            ardia_theme::layout::lights::LITTLE_ARDIA_CENTER,
        ),
        min: size(
            px(ardia_theme::layout::LITTLE_ARDIA_MIN_SIZE[0]),
            px(ardia_theme::layout::LITTLE_ARDIA_MIN_SIZE[1]),
        ),
        background: target.background,
        host_window: target.host_window,
        resizable: true,
        deep_color: false,
    });
    options.kind = window::little_ardia_kind(host.opens_as_child_popup(&target.window_id), cx);
    options.window_decorations = Some(window::client_frame::wanted_decorations(
        state.settings.window_buttons,
    ));
    let regular = !little.profile_id.is_incognito();
    let id = target.window_id.clone();
    let view_host = Arc::clone(&host);
    let handle = cx.open_window(options, move |window, cx| {
        if regular {
            profiled::watch_window(ardia_profile::FrameSlot::Little, window, cx);
        }
        crate::window_health::watch_frames(window);
        dead_click::watch(
            window,
            Some(view_host.store()),
            Surface::Browser(id.clone()),
        );
        cx.new(|cx| little_ardia::LittleArdiaWindowView::new(view_host, id, window, cx))
    })?;
    host.register_gpui_window(target.window_id, handle.into());
    Ok(handle.into())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UtilityPlacement {
    pub origin: Option<[f32; 2]>,
    pub size: [f32; 2],
}

impl UtilityPlacement {
    pub fn centered(size: [f32; 2]) -> Self {
        Self { origin: None, size }
    }

    fn bounds(self, cx: &App) -> gpui::Bounds<gpui::Pixels> {
        let size = size(px(self.size[0]), px(self.size[1]));
        match self.origin {
            Some([x, y]) => gpui::Bounds {
                origin: gpui::point(px(x), px(y)),
                size,
            },
            None => gpui::Bounds::centered(None, size, cx),
        }
    }
}

fn utility_options(
    class: window::WindowClass,
    title: &'static str,
    placement: UtilityPlacement,
    min: [f32; 2],
    resizable: bool,
    cx: &App,
) -> gpui::WindowOptions {
    window::window_options(window::WindowSpec {
        bounds: placement.bounds(cx),
        class,
        title,
        lights: primitives::theme_bridge::traffic_light_origin(
            ardia_theme::layout::lights::SETTINGS_CENTER,
        ),
        min: size(px(min[0]), px(min[1])),
        background: false,
        host_window: None,
        resizable,
        deep_color: false,
    })
}

pub fn open_settings_window(
    host: Arc<dyn UiHost>,
    cx: &mut App,
) -> anyhow::Result<AnyWindowHandle> {
    open_settings_window_with_focus(host, None, true, cx)
}

pub fn open_settings_window_with_focus(
    host: Arc<dyn UiHost>,
    placement: Option<UtilityPlacement>,
    focus: bool,
    cx: &mut App,
) -> anyhow::Result<AnyWindowHandle> {
    let show = placement.is_none();
    let placement =
        placement.unwrap_or_else(|| UtilityPlacement::centered(settings::SETTINGS_SIZE));
    let mut options = utility_options(
        window::WindowClass::Settings,
        "Settings",
        placement,
        settings::SETTINGS_MIN_SIZE,
        true,
        cx,
    );
    options.show = show;
    options.focus = focus;
    options.kind = window::floating_kind_on(crate::platform::current(cx));
    options.window_decorations = Some(window::client_frame::wanted_decorations(
        host.store().snapshot().settings.window_buttons,
    ));
    settings::section_telemetry::note_open_asked();
    let handle = cx.open_window(options, move |window, cx| {
        profiled::watch_window(ardia_profile::FrameSlot::Settings, window, cx);
        crate::window_health::watch_frames(window);
        dead_click::watch(window, Some(host.store()), Surface::Settings);
        cx.new(|cx| settings::SettingsWindowView::new(host, window, cx))
    })?;
    Ok(handle.into())
}

pub fn bring_forward_utility(handle: AnyWindowHandle, activate: bool, cx: &mut App) -> bool {
    handle
        .update(cx, |view, window, cx| {
            if let Ok(settings) = view.downcast::<settings::SettingsWindowView>() {
                settings.update(cx, |settings, cx| settings.reopen(window, cx));
            }
            if activate {
                window.activate_window();
            }
        })
        .is_ok()
}

pub fn open_plugin_inspector_window(cx: &mut App) -> anyhow::Result<AnyWindowHandle> {
    let options = utility_options(
        window::WindowClass::Main,
        plugins::inspector::TITLE,
        UtilityPlacement::centered(plugins::inspector::SIZE),
        plugins::inspector::MIN_SIZE,
        true,
        cx,
    );
    let handle = cx.open_window(options, |window, cx| {
        profiled::watch_window(ardia_profile::FrameSlot::Settings, window, cx);
        crate::window_health::watch_frames(window);
        dead_click::watch(window, None, Surface::Inspector);
        cx.new(plugins::inspector::PluginInspectorView::new)
    })?;
    Ok(handle.into())
}

pub fn open_import_window(host: Arc<dyn UiHost>, cx: &mut App) -> anyhow::Result<AnyWindowHandle> {
    open_import(
        host,
        UtilityPlacement::centered(import::IMPORT_SIZE),
        true,
        cx,
    )
}

pub fn open_import_window_unshown(
    host: Arc<dyn UiHost>,
    placement: UtilityPlacement,
    cx: &mut App,
) -> anyhow::Result<AnyWindowHandle> {
    open_import(host, placement, false, cx)
}

fn open_import(
    host: Arc<dyn UiHost>,
    placement: UtilityPlacement,
    show: bool,
    cx: &mut App,
) -> anyhow::Result<AnyWindowHandle> {
    let mut options = utility_options(
        window::WindowClass::Import,
        "Import from Another Browser",
        placement,
        import::IMPORT_SIZE,
        false,
        cx,
    );
    options.show = show;
    options.kind = window::floating_kind_on(crate::platform::current(cx));
    let handle = cx.open_window(options, move |window, cx| {
        profiled::watch_window(ardia_profile::FrameSlot::Settings, window, cx);
        crate::window_health::watch_frames(window);
        dead_click::watch(window, Some(host.store()), Surface::Import);
        cx.new(|cx| import::ImportWindowView::new(host, window, cx))
    })?;
    Ok(handle.into())
}

pub fn intro_uses_onboarding_window(cx: &App) -> bool {
    !crate::platform::current(cx).is_mac() || cx.reduce_motion()
}

pub fn open_intro_window(host: Arc<dyn UiHost>, cx: &mut App) -> anyhow::Result<AnyWindowHandle> {
    if intro_uses_onboarding_window(cx) {
        return if crate::platform::current(cx).is_mac() {
            open_onboarding_picker(host, true, cx)
        } else {
            open_onboarding_window(host, cx)
        };
    }
    onboarding::intro_window::open(host, cx)
}

pub fn open_onboarding_window(
    host: Arc<dyn UiHost>,
    cx: &mut App,
) -> anyhow::Result<AnyWindowHandle> {
    open_setup(host, false, true, cx)
}

pub fn open_onboarding_picker(
    host: Arc<dyn UiHost>,
    focus: bool,
    cx: &mut App,
) -> anyhow::Result<AnyWindowHandle> {
    open_setup(host, true, focus, cx)
}

fn open_setup(
    host: Arc<dyn UiHost>,
    picker: bool,
    focus: bool,
    cx: &mut App,
) -> anyhow::Result<AnyWindowHandle> {
    let mut options = utility_options(
        window::WindowClass::Main,
        "Welcome to Ardia",
        UtilityPlacement::centered(onboarding::ONBOARDING_SIZE),
        [640.0, 480.0],
        true,
        cx,
    );
    options.focus = focus;
    if picker && let Some(browser) = onboarding::intro_window::browser_frame(host.as_ref(), cx) {
        options.window_bounds = Some(gpui::WindowBounds::Windowed(browser.bounds));
        options.display_id = Some(browser.display);
    }
    let handle = cx.open_window(options, move |window, cx| {
        profiled::watch_window(ardia_profile::FrameSlot::Onboarding, window, cx);
        crate::window_health::watch_frames(window);
        dead_click::watch(window, Some(host.store()), Surface::Onboarding);
        cx.new(|cx| onboarding::OnboardingWindowView::open(host, picker, window, cx))
    })?;
    Ok(handle.into())
}
