use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Arc;

use ardia_state::WindowId;
use ardia_state::windows::WindowKind;
use ardia_theme::tokens::{self, space};
use ardia_ui::look::system_dark;
use ardia_ui::primitives::theme_bridge::hsla;
use ardia_ui::primitives::tokens::typography::TextRole;
use ardia_ui::{OpenWindowTarget, UiHost, UtilityWindowKind};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, ExternalWindowHandle, IntoElement,
    ParentElement, Render, SharedString, Styled, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, px, size,
};

use crate::coordinator::{AppCoordinator, HostedWindow, ShellEffect};

mod backend;
mod dock;
mod downloads;
mod effects;
mod images;
mod pump;
pub(crate) use pump::{WakeReceiver, wake_channel};
mod utility;

pub(crate) use backend::ShellBackend;
pub use dock::{FLOATING_WINDOW_LEVEL, ShownWindow, floats_over_the_app};
use downloads::DownloadsChoice;
pub use downloads::DownloadsQuestion;
pub(crate) use images::{ImageFetchLimiter, MAX_GPUI_IMAGE_BYTES, check_decoded_image_dimensions};
pub use platform::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellMode {
    Hosted,
    Standalone,
}

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = ardia, no_json)]
pub struct MenuCommand {
    pub command: String,
    pub arg: Option<String>,
}

pub struct PlaceholderView {
    coordinator: Arc<AppCoordinator>,
    window: Option<WindowId>,
    title: SharedString,
}

impl Render for PlaceholderView {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let state = self.coordinator.store().snapshot();
        let roles = tokens::roles(system_dark(window.appearance()));
        let mut column = TextRole::Body
            .apply(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::XS))
                    .p(px(space::XL))
                    .bg(hsla(roles.panel))
                    .text_color(hsla(roles.text_primary)),
            )
            .child(TextRole::Heading.apply(div()).child(self.title.clone()));
        if let Some(window) = self
            .window
            .as_ref()
            .and_then(|id| state.window(id.as_str()))
        {
            let active = window.active_tab().cloned();
            for tab in state.view_tabs(window.id.as_str(), None) {
                let marker = if active.as_ref() == Some(&tab.id) {
                    "●"
                } else {
                    "○"
                };
                let busy = if tab.live.loading { " …" } else { "" };
                column =
                    column.child(div().child(format!("{marker} {}{busy}", tab.display_title())));
            }
        }
        column
    }
}

fn external(host: Option<HostedWindow>) -> Option<ExternalWindowHandle> {
    let host = host?;
    let window = NonNull::new(host.window as *mut c_void)?;
    let view = NonNull::new(host.view as *mut c_void);
    Some(unsafe { ExternalWindowHandle::new(window, view) })
}

pub fn open_placeholder(
    cx: &mut App,
    coordinator: &Arc<AppCoordinator>,
    window: Option<WindowId>,
    title: &str,
    host: Option<ExternalWindowHandle>,
) -> anyhow::Result<AnyWindowHandle> {
    let focus = window
        .as_ref()
        .map_or(!coordinator.config().background, |id| {
            coordinator.should_focus_browser_window(id)
        });
    open_placeholder_with_focus(cx, coordinator, window, title, host, focus)
}

fn open_placeholder_with_focus(
    cx: &mut App,
    coordinator: &Arc<AppCoordinator>,
    window: Option<WindowId>,
    title: &str,
    host: Option<ExternalWindowHandle>,
    focus: bool,
) -> anyhow::Result<AnyWindowHandle> {
    let bounds = host
        .is_none()
        .then(|| WindowBounds::Windowed(Bounds::centered(None, size(px(1100.), px(740.)), cx)));
    let options = WindowOptions {
        window_bounds: bounds,
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from(title.to_owned())),
            ..TitlebarOptions::default()
        }),
        focus,
        show: true,
        host_window: host,
        app_id: Some(ardia_ui::window::WindowClass::Main.app_id()),
        ..WindowOptions::default()
    };
    let view = PlaceholderView {
        coordinator: coordinator.clone(),
        window,
        title: SharedString::from(title.to_owned()),
    };
    let handle = cx.open_window(options, move |window, cx| {
        ardia_ui::window_health::watch_frames(window);
        cx.new(move |cx| {
            cx.on_release(|view: &mut PlaceholderView, _| {
                crate::window_roles::forget_floating(view.window.as_ref())
            })
            .detach();
            view
        })
    })?;
    Ok(handle.into())
}

fn watch_closed_windows(coordinator: Arc<AppCoordinator>, cx: &mut App) {
    cx.on_window_closed(move |cx, closed| {
        crate::window_watch::closed(closed);
        crate::mouse_shortcuts::forget_settings_window(closed);
        Shell::window_closed(&coordinator, closed);
        if let Some(window) = coordinator.state_window_for_gpui(closed) {
            coordinator.unregister_gpui_window(window);
        }
        crate::window_roles::restack_utilities(&coordinator, cx);
        if cx.windows().is_empty() {
            coordinator.effect(ShellEffect::WindowsRanOut);
        }
    })
    .detach();
}

pub struct Shell {
    pub(crate) coordinator: Arc<AppCoordinator>,
    quits_with_last_window: bool,
    windows_ran_out: bool,
    mode: ShellMode,
    utility: HashMap<UtilityWindowKind, AnyWindowHandle>,
    little_search: Option<AnyWindowHandle>,
    menus: platform::MenuState,
    presented_browser: bool,
    opened_browser: bool,
    onboarding_waits: Option<UtilityWindowKind>,
    pending_focus: Option<(WindowId, Option<String>)>,
    interface_scale: f32,
    health_refreshed: Option<std::time::Instant>,
}

pub(crate) const INPUT_WINDOWS: [&str; 5] = [
    crate::synthetic_input::IMPORT_WINDOW,
    crate::synthetic_input::SETTINGS_WINDOW,
    crate::synthetic_input::ONBOARDING_WINDOW,
    crate::synthetic_input::RECORDING_PILL_WINDOW,
    ardia_ui::little_search::WINDOW_ID,
];

impl Shell {
    pub fn new(coordinator: Arc<AppCoordinator>, mode: ShellMode) -> Self {
        Self {
            coordinator,
            quits_with_last_window: crate::last_window::QUITS_WITH_LAST_WINDOW,
            windows_ran_out: false,
            mode,
            utility: HashMap::new(),
            little_search: None,
            menus: platform::MenuState::default(),
            presented_browser: false,
            opened_browser: false,
            onboarding_waits: None,
            pending_focus: None,
            interface_scale: ardia_ui::scale::current(),
            health_refreshed: None,
        }
    }

    fn follow_interface_scale(&mut self, cx: &mut App) {
        ardia_ui::scale::sync(&self.coordinator.store().snapshot(), cx);
        let now = ardia_ui::scale::current();
        let was = std::mem::replace(&mut self.interface_scale, now);
        if (now - was).abs() <= f32::EPSILON {
            return;
        }
        for (kind, handle) in &self.utility {
            let kind = *kind;
            let _ = handle.update(cx, |_, window, _| {
                if let Some(native) = crate::window_frames::utility_native(window) {
                    ardia_telemetry::counts::count("utility_windows_rescaled");
                    crate::window_frames::rescale_utility(native, kind, was, now);
                }
            });
        }
    }

    fn follow_key_utility(&self, cx: &App) {
        let active = cx.active_window().map(|handle| handle.window_id());
        let kind = active.and_then(|id| {
            self.utility
                .iter()
                .find(|(_, handle)| handle.window_id() == id)
                .map(|(kind, _)| *kind)
        });
        self.coordinator.follow_key_utility(kind);
    }

    fn browser_or_little_search(&self, window: &WindowId) -> Option<AnyWindowHandle> {
        if window.as_str() == ardia_ui::little_search::WINDOW_ID {
            self.little_search
        } else {
            self.coordinator.gpui_window(window)
        }
    }

    pub fn run_pump(&mut self, cx: &mut App) -> bool {
        follow_platform_focus(&self.coordinator, cx);
        crate::window_watch::pumped(&self.coordinator, &mut self.health_refreshed, cx);
        self.follow_key_utility(cx);
        crate::window_looks::follow_window_looks(&self.coordinator, cx);
        self.follow_interface_scale(cx);
        if self.apply_effects(cx) {
            return true;
        }
        let report = self.coordinator.pump();
        let opened = self.apply_effects(cx);
        self.check_windows_ran_out(cx);
        let hidden =
            crate::hidden_frames::nudges_hidden_windows(self.coordinator.config().background);
        for window in report.refresh {
            if let Some(handle) = self.browser_or_little_search(&window) {
                let repaint = report.repaint.contains(&window);
                if let Some(browser) = handle.downcast::<ardia_ui::BrowserWindowView>() {
                    let _ = browser.update(cx, |view, window, cx| {
                        view.sync_store(window, cx);
                        if repaint {
                            window.refresh();
                        }
                        if hidden {
                            crate::hidden_frames::request_frame(window);
                        }
                    });
                } else {
                    let _ = handle.update(cx, |_, window, _| {
                        window.refresh();
                        if hidden {
                            crate::hidden_frames::request_frame(window);
                        }
                    });
                }
            }
        }
        if !opened {
            self.sync_menu(cx);
        }
        opened
    }

    fn apply_effects(&mut self, cx: &mut App) -> bool {
        self.opened_browser = false;
        for effect in self.coordinator.take_effects() {
            if effect == ShellEffect::WindowsRanOut {
                self.windows_ran_out = true;
                continue;
            }
            self.apply(effect, cx);
        }
        std::mem::take(&mut self.opened_browser)
    }

    fn check_windows_ran_out(&mut self, cx: &mut App) {
        if std::mem::take(&mut self.windows_ran_out) {
            self.apply(ShellEffect::WindowsRanOut, cx);
        }
    }

    fn open_browser_window(
        &mut self,
        window: WindowId,
        kind: WindowKind,
        host: Option<HostedWindow>,
        cx: &mut App,
    ) {
        if self.coordinator.gpui_window(&window).is_some() {
            return;
        }
        if self
            .coordinator
            .store()
            .snapshot()
            .window(window.as_str())
            .is_none()
        {
            return;
        }
        self.coordinator.theme_stale();
        if let Some(host) = host
            && !self.coordinator.host_alive(&window, host)
        {
            log::debug!("{window}'s engine window closed before it could show");
            return;
        }
        let background = !self.coordinator.should_focus_browser_window(&window);
        let target = OpenWindowTarget {
            window_id: window.clone(),
            host_window: external(host),
            background,
        };
        let ui: Arc<dyn UiHost> = self.coordinator.clone();
        let opening = ardia_profile::window_opening(match kind {
            WindowKind::LittleArdia => ardia_profile::FrameSlot::Little,
            _ => ardia_profile::FrameSlot::Main,
        });
        let opened = match kind {
            WindowKind::LittleArdia => ardia_ui::open_little_ardia_window(ui, target.clone(), cx),
            _ => ardia_ui::open_browser_window(ui, target.clone(), cx),
        };
        opening.opened(opened.as_ref().map_or(0, |h| h.window_id().as_u64()));
        let handle = match opened {
            Ok(handle) => handle,
            Err(problem) => {
                log::info!("ardia-ui didn't open {window} ({problem}), so a placeholder stands in");
                let title = match kind {
                    WindowKind::LittleArdia => "Little Ardia",
                    WindowKind::Incognito => "Ardia — Incognito",
                    _ => "Ardia",
                };
                match open_placeholder(
                    cx,
                    &self.coordinator,
                    Some(window.clone()),
                    title,
                    target.host_window,
                ) {
                    Ok(handle) => handle,
                    Err(problem) => {
                        log::error!("{window} has no window on screen: {problem}");
                        return;
                    }
                }
            }
        };
        crate::window_watch::opened(handle, crate::window_watch::category(kind), cx);
        crate::window_roles::mark_browser_window(handle, &window, kind, cx);
        self.coordinator
            .register_gpui_window(window.clone(), handle);
        self.observe_browser(&window, kind, handle, cx);
        if host.is_none()
            && self
                .coordinator
                .engine()
                .is_some_and(|engine| engine.app_owns_windows())
            && let Ok(Some((native, content))) = handle.update(cx, |_, window, cx| {
                crate::popup_host::app_window_surface(window, handle, cx)
            })
        {
            self.coordinator.attach_app_window(&window, native, content);
        }
        let opening = (kind == WindowKind::LittleArdia).then(|| {
            let opening = crate::little_handoff::take_opening(&window);
            if !opening.from_link || opening.return_to.is_some() {
                crate::little_handoff::opened(&window, opening.return_to.as_ref());
            }
            opening
        });
        if let Some((_, token)) = self.pending_focus.take_if(|(id, _)| id == &window) {
            if !background {
                Self::focus_window(handle, token.as_deref(), cx);
            }
        } else if host.is_some() {
            self.present(&window, handle, opening.as_ref(), cx);
        }
        self.presented_browser = true;
        self.opened_browser = true;
        if let Some(kind) = self.onboarding_waits.take() {
            self.open_utility(kind, cx);
        }
    }

    fn present(
        &mut self,
        window: &WindowId,
        handle: AnyWindowHandle,
        opening: Option<&crate::little_handoff::Opening>,
        cx: &mut App,
    ) {
        crate::window_present::present_browser(
            &self.coordinator,
            window,
            handle,
            self.presented_browser,
            opening,
            cx,
        );
    }
}

pub const WINDOWS_APP_ID: &str = "Ardia.Browser";
pub const WINDOWS_APP_NAME: &str = "Ardia";

pub fn install(
    cx: &mut App,
    coordinator: Arc<AppCoordinator>,
    wakes: WakeReceiver,
    mode: ShellMode,
) {
    Shell::install_identity(cx);
    if !ardia_platform::scheduling::ThreadRole::Interactive.apply() {
        log::debug!("the host kept the UI thread at its existing priority");
    }
    images::install(cx);
    let icons = coordinator.weak();
    ardia_ui::primitives::favicon::start_data_uri_decoder(cx, move |uri, theme| {
        if let Some(app) = icons.upgrade() {
            app.data_icon_ready(uri, theme);
        }
    });
    prewarm_ui_fonts(cx, &coordinator);
    if let Some(dir) = coordinator.config().data_dir.as_deref() {
        crate::symbols::warm_from_last_launch(dir);
    }
    coordinator.after_first_windows(|_| crate::symbols::first_windows_shown());
    let _ = coordinator
        .background_executor
        .set(cx.background_executor().clone());
    let executor = cx.foreground_executor().clone();
    coordinator.attach_spawner(move |task| executor.spawn(task).detach());
    crate::dev_hot_tokens::install(cx, coordinator.config().data_dir.as_deref());
    Shell::install_controls(cx, mode);
    ardia_ui::bind_global_keybindings(cx);
    crate::text_services::install(cx, coordinator.clone());
    Shell::install_scripting(cx, &coordinator);
    crate::profiling::observe_keys(cx);
    crate::pip_activation::install(&coordinator);
    crate::system_contrast::install(cx, &coordinator);
    crate::screen_lock::install(&coordinator);
    crate::link_activation::install(&coordinator);
    crate::little_handoff::install(&coordinator);
    crate::updater::start_for(&coordinator);
    crate::popup_host::install(&coordinator);
    {
        let coordinator = coordinator.clone();
        cx.on_action(move |action: &MenuCommand, cx| {
            follow_platform_focus(&coordinator, cx);
            coordinator.focus_platform_window();
            if let Err(problem) =
                coordinator.run_menu_command(&action.command, action.arg.as_deref())
            {
                log::debug!("{} didn't run: {problem}", action.command);
            }
        });
    }
    {
        let coordinator = coordinator.clone();
        cx.on_app_quit(move |_| {
            let coordinator = coordinator.clone();
            async move {
                crate::updater::stop_retries();
                coordinator.begin_shutdown();
                crate::webkit::page::close_main_pump();
                if !coordinator.flush() {
                    log::warn!("the session didn't finish saving before quitting");
                }
                crate::telemetry::quit();
            }
        })
        .detach();
    }
    watch_closed_windows(coordinator.clone(), cx);
    if crate::hidden_frames::nudges_hidden_windows(coordinator.config().background) {
        crate::hidden_frames::keep_drawing(cx);
    }
    crate::plugins::v3::install_ui(cx, &coordinator);
    let mut shell = Shell::new(coordinator.clone(), mode);
    bind_launch_shortcuts(&coordinator, cx);
    coordinator.show_windows_before_tabs();
    coordinator.start();
    let opened_first = shell.run_pump(cx);
    cx.spawn(async move |cx| pump::keep_pumping(shell, wakes, opened_first, cx).await)
        .detach();
}

fn bind_launch_shortcuts(coordinator: &AppCoordinator, cx: &mut App) {
    let state = coordinator.store().snapshot();
    let _settled = cx.new(|cx: &mut Context<()>| {
        platform::install_shift_layer(cx);
        ardia_ui::keybindings::sync(&state, cx);
    });
}

fn ui_font_set(base: &gpui::Font) -> (Vec<gpui::Font>, Vec<gpui::Font>) {
    use gpui::FontWeight as W;
    let tabular = gpui::FontFeatures(Arc::new(vec![("tnum".into(), 1)]));
    let with = |weight, features: &gpui::FontFeatures| gpui::Font {
        weight,
        features: features.clone(),
        ..base.clone()
    };
    let first = [W::EXTRA_LIGHT, W::LIGHT, W::NORMAL, W::MEDIUM, W::SEMIBOLD]
        .map(|weight| with(weight, &base.features));
    let mut later = vec![with(W::BOLD, &base.features)];
    later.extend([W::NORMAL, W::MEDIUM, W::SEMIBOLD, W::BOLD].map(|weight| with(weight, &tabular)));
    (first.to_vec(), later)
}

fn prewarm_ui_fonts(cx: &App, coordinator: &AppCoordinator) {
    let base = gpui::font(ardia_ui::look::ui_font());
    let (mut first, later) = ui_font_set(&base);
    first.push(gpui::font(ardia_ui::look::mono_font()));
    let wordmark = gpui::Font {
        weight: gpui::FontWeight::EXTRA_LIGHT,
        ..base.clone()
    };
    let tagline = gpui::Font {
        weight: gpui::FontWeight::LIGHT,
        ..base.clone()
    };
    let button = gpui::Font {
        weight: gpui::FontWeight::MEDIUM,
        ..base
    };
    let text = cx.text_system().clone();
    let executor = cx.background_executor().clone();
    let warm = {
        let text = text.clone();
        let executor = executor.clone();
        move |fonts: Vec<gpui::Font>| {
            let text = text.clone();
            executor
                .spawn(async move { text.prewarm_fonts(&fonts) })
                .detach();
        }
    };
    warm(first);
    executor
        .spawn(async move {
            let _ = text.layout_width(text.resolve_font(&wordmark), gpui::px(64.), 'A');
            let _ = text.layout_width(text.resolve_font(&tagline), gpui::px(17.), 'Y');
            let _ = text.layout_width(text.resolve_font(&button), gpui::px(13.), 'S');
        })
        .detach();
    coordinator.after_first_windows(move |_| warm(later));
}

fn follow_platform_focus(coordinator: &AppCoordinator, cx: &App) {
    let active = cx.active_window();
    Shell::note_app_active(coordinator, active.is_some());
    let browser = active.and_then(|handle| coordinator.state_window_for_gpui(handle.window_id()));
    coordinator.follow_platform_focus(browser.as_ref());
}

impl AppCoordinator {
    pub fn state_window_for_gpui(&self, closed: gpui::WindowId) -> Option<WindowId> {
        self.bridge
            .lock()
            .gpui
            .iter()
            .find(|(_, handle)| handle.window_id() == closed)
            .map(|(window, _)| window.clone())
    }
}

#[cfg(test)]
mod tests;
