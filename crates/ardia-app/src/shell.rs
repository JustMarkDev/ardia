use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Arc;

use ardia_state::WindowId;
use ardia_state::windows::WindowKind;
use ardia_ui::{OpenWindowTarget, UiHost, UtilityWindowKind};
use futures::channel::mpsc::UnboundedReceiver;
use futures::{AsyncReadExt as _, FutureExt as _, future::BoxFuture};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, ClipboardItem, Context, ExternalWindowHandle,
    IntoElement, ParentElement, Render, SharedString, Styled, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, px, rgb, size,
};
use http_client::{AsyncBody, Request, Response};

use crate::coordinator::{AppCoordinator, HostedWindow, ShellEffect};

const FIRST_FRAME_TURN: std::time::Duration = std::time::Duration::from_millis(1);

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
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let state = self.coordinator.store().snapshot();
        let mut column = div()
            .size_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_4()
            .bg(rgb(0x1a1a1f))
            .text_color(rgb(0xe9e9ef))
            .text_sm()
            .child(div().text_lg().child(self.title.clone()));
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
    let bounds = host
        .is_none()
        .then(|| WindowBounds::Windowed(Bounds::centered(None, size(px(1100.), px(740.)), cx)));
    let options = WindowOptions {
        window_bounds: bounds,
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from(title.to_owned())),
            ..TitlebarOptions::default()
        }),
        focus: !coordinator.config().background,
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
    let handle = cx.open_window(options, move |_, cx| {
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

#[cfg(target_os = "macos")]
#[derive(Clone, Debug, PartialEq, Eq)]
struct MenuSyncKey {
    menu_revision: u64,
    live_revision: u64,
    extension_lists_revision: u64,
    shift_layer_epoch: u64,
    focused_window: Option<WindowId>,
    command_window: Option<WindowId>,
    active_tab: Option<ardia_state::TabId>,
    settings_is_key: bool,
    on_top: bool,
    active_bound: bool,
    peek_bound: bool,
    active_reader: Option<ardia_ui::ReaderStatus>,
    peek_reader: Option<ardia_ui::ReaderStatus>,
    locale: ardia_ui::i18n::Locale,
}

fn watch_closed_windows(coordinator: Arc<AppCoordinator>, cx: &mut App) {
    cx.on_window_closed(move |cx, closed| {
        #[cfg(target_os = "macos")]
        coordinator.unregister_settings_window(closed);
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ShortcutKey {
    signature: u64,
    shift_layer_epoch: u64,
}

pub struct Shell {
    coordinator: Arc<AppCoordinator>,
    quits_with_last_window: bool,
    windows_ran_out: bool,
    mode: ShellMode,
    utility: HashMap<UtilityWindowKind, AnyWindowHandle>,
    little_search: Option<AnyWindowHandle>,
    menu_signature: Option<(u64, Option<ShortcutKey>)>,
    #[cfg(target_os = "macos")]
    menu_shortcuts: Option<(ShortcutKey, ardia_state::shortcuts::ShortcutMap)>,
    #[cfg(target_os = "macos")]
    pending_menu: Option<menu::PendingMenu>,
    #[cfg(all(test, target_os = "macos"))]
    shortcut_resolutions: usize,
    #[cfg(target_os = "macos")]
    menu_sync_key: Option<MenuSyncKey>,
    #[cfg(target_os = "macos")]
    menu_rebuilds: u64,
    #[cfg(target_os = "macos")]
    menu_sync_deferred: bool,
    presented_browser: bool,
    opened_browser: bool,
    onboarding_waits: Option<UtilityWindowKind>,
    pending_focus: Option<WindowId>,
    interface_scale: f32,
}

mod downloads;
#[cfg(target_os = "macos")]
mod menu;
mod utility;

pub(crate) const INPUT_WINDOWS: [&str; 4] = [
    crate::synthetic_input::SETTINGS_WINDOW,
    crate::synthetic_input::ONBOARDING_WINDOW,
    crate::synthetic_input::RECORDING_PILL_WINDOW,
    ardia_ui::little_search::WINDOW_ID,
];

pub use downloads::DownloadsQuestion;

impl Shell {
    pub fn new(coordinator: Arc<AppCoordinator>, mode: ShellMode) -> Self {
        Self {
            coordinator,
            quits_with_last_window: crate::last_window::QUITS_WITH_LAST_WINDOW,
            windows_ran_out: false,
            mode,
            utility: HashMap::new(),
            little_search: None,
            menu_signature: None,
            #[cfg(target_os = "macos")]
            menu_shortcuts: None,
            #[cfg(target_os = "macos")]
            pending_menu: None,
            #[cfg(all(test, target_os = "macos"))]
            shortcut_resolutions: 0,
            #[cfg(target_os = "macos")]
            menu_sync_key: None,
            #[cfg(target_os = "macos")]
            menu_rebuilds: 0,
            #[cfg(target_os = "macos")]
            menu_sync_deferred: false,
            presented_browser: false,
            opened_browser: false,
            onboarding_waits: None,
            pending_focus: None,
            interface_scale: ardia_ui::scale::current(),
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

    pub fn run_pump(&mut self, cx: &mut App) -> bool {
        follow_platform_focus(&self.coordinator, cx);
        self.follow_key_utility(cx);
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
            if let Some(handle) = self.coordinator.gpui_window(&window) {
                if let Some(browser) = handle.downcast::<ardia_ui::BrowserWindowView>() {
                    let _ = browser.update(cx, |view, window, cx| {
                        view.sync_store(window, cx);
                        window.refresh();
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

    fn apply(&mut self, effect: ShellEffect, cx: &mut App) {
        match effect {
            ShellEffect::OpenBrowserWindow { window, kind, host } => {
                self.open_browser_window(window, kind, host, cx)
            }
            ShellEffect::CloseWindow { window } => {
                if self.pending_focus.as_ref() == Some(&window) {
                    self.pending_focus = None;
                }
                if let Some(handle) = self.coordinator.gpui_window(&window) {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
                self.coordinator.unregister_gpui_window(window);
                crate::window_roles::restack_utilities(&self.coordinator, cx);
            }
            ShellEffect::FocusWindow { window } => {
                self.pending_focus = None;
                let background = self.coordinator.config().background;
                if let Some(handle) = self.coordinator.gpui_window(&window) {
                    if background {
                        let _ = handle.update(cx, |_, window, _| restore_minimized(window));
                    } else {
                        Self::focus_window(handle, cx);
                    }
                } else if !background
                    && self
                        .coordinator
                        .store()
                        .read(|state| state.windows.contains_key(&window))
                {
                    self.pending_focus = Some(window);
                }
            }
            ShellEffect::DockReopened => self.coordinator.reopen(cx),
            ShellEffect::ActivateNotification { window, token } => {
                if !self.coordinator.config().background
                    && let Some(handle) = self.coordinator.gpui_window(&window)
                {
                    let _ = handle.update(cx, |_, window, _| {
                        window.activate_window_with_token(token.as_deref());
                    });
                }
            }
            ShellEffect::OpenUtility(
                kind @ (UtilityWindowKind::Onboarding | UtilityWindowKind::Intro),
            ) if !self.presented_browser => {
                self.onboarding_waits = Some(kind);
            }
            ShellEffect::OpenUtility(kind) => self.open_utility(kind, cx),
            ShellEffect::OpenOnboardingPicker => {
                self.show_utility(UtilityWindowKind::Onboarding, false, cx)
            }
            ShellEffect::UtilityCommand { kind, command } => {
                if let Some(handle) = self.utility.get(&kind).copied() {
                    let ran = handle.update(cx, |_, window, cx| {
                        window.dispatch_action(ardia_ui::keybindings::action_for(&command), cx);
                    });
                    if ran.is_err() {
                        log::debug!("{command} found the {kind:?} window closed");
                    }
                }
            }
            ShellEffect::OpenSettings(destination) => {
                if let Some(destination) = destination {
                    ardia_ui::settings::request(destination, cx);
                }
                self.open_utility(UtilityWindowKind::Settings, cx);
            }
            #[cfg(not(target_os = "macos"))]
            ShellEffect::ChooseSyncFolder { id, prompt } => {
                if self.coordinator.pending_sync_picker(id) {
                    let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
                        files: false,
                        directories: true,
                        multiple: false,
                        prompt: Some(prompt.into()),
                    });
                    let coordinator = self.coordinator.clone();
                    self.coordinator
                        .spawn_under(crate::counted::token(), async move {
                            let folder = ardia_ui::file_prompt::chosen_path(paths, "sync folder")
                                .await
                                .and_then(|path| path.into_os_string().into_string().ok());
                            coordinator.answer_sync_picker(id, folder);
                        });
                }
            }
            ShellEffect::ChoosePath { id, request } => {
                if self.coordinator.pending_path_picker(id) {
                    let picker = request.picker();
                    let picked: futures::future::LocalBoxFuture<
                        'static,
                        crate::path_picker::Picked,
                    > = match request.open_options() {
                        Some(options) => Box::pin(ardia_ui::file_prompt::picked_path(
                            cx.prompt_for_paths(options),
                        )),
                        None => Box::pin(ardia_ui::file_prompt::picked_new_path(
                            cx.prompt_for_new_path(
                                &crate::path_picker::save_folder(),
                                request.suggested_name(),
                            ),
                        )),
                    };
                    let coordinator = self.coordinator.clone();
                    self.coordinator
                        .spawn_under(crate::counted::token(), async move {
                            let picked = picked.await;
                            if let Err(problem) = &picked {
                                log::error!("the {picker} picker {problem}");
                            }
                            coordinator.answer_path_picker(id, picked);
                        });
                }
            }
            ShellEffect::OpenPluginSettings(name) => {
                ardia_ui::settings::request_plugin_page(&name, cx);
                self.open_utility(UtilityWindowKind::Settings, cx);
            }
            #[cfg(target_os = "linux")]
            ShellEffect::UpdateNotice(notice, carried) => {
                self.show_update_notice(notice, carried, cx)
            }
            ShellEffect::Confirm(request) => {
                let coordinator = self.coordinator.clone();
                let shown = request
                    .window
                    .as_ref()
                    .and_then(|window| self.coordinator.gpui_window(window))
                    .or_else(|| cx.active_window());
                let prompt = shown.and_then(|handle| {
                    handle
                        .update(cx, |_, window, cx| {
                            request.prompt().show(window, cx, &request.title)
                        })
                        .ok()
                });
                let id = request.id;
                let carried = crate::counted::carried();
                match prompt {
                    Some(prompt) => cx
                        .spawn(async move |_| {
                            let answered = prompt.await;
                            let _counting = carried.enter();
                            match answered {
                                Ok(choice) => coordinator.answer_confirm(id, choice == 0),
                                Err(_) => coordinator.unanswered_confirm(id),
                            }
                        })
                        .detach(),
                    None => coordinator.unanswered_confirm(id),
                }
            }
            ShellEffect::ConfirmCloseWithDownloads {
                window,
                request,
                count,
                quitting,
            } => {
                let coordinator = self.coordinator.clone();
                self.ask_about_downloads(
                    window,
                    DownloadsQuestion::new(count, quitting),
                    false,
                    cx,
                    move |choice: DownloadsChoice| {
                        coordinator.answer_downloads_question(request, choice.leave, choice.chosen);
                    },
                );
            }
            ShellEffect::ConfirmQuitWithDownloads { count, attempt } => {
                self.ask_about_quitting_with_downloads(count, attempt, cx);
            }
            ShellEffect::DismissQuitQuestion { attempt } => dismiss_quit_question(attempt),
            ShellEffect::WindowsRanOut => {
                if self.quits_with_last_window && cx.windows().is_empty() {
                    self.coordinator.quit_if_no_window_is_left();
                }
            }
            ShellEffect::PluginPageMenu(tab) => {
                if let Some(id) = self.coordinator.window_of(&tab)
                    && let Some(handle) = self.coordinator.gpui_window(&id)
                    && let Some(browser) = handle.downcast::<ardia_ui::BrowserWindowView>()
                {
                    let _ = browser.update(cx, |view, window, cx| {
                        view.show_plugin_page_menu(tab, window, cx)
                    });
                }
            }
            ShellEffect::InstallMenu => {
                self.menu_signature = None;
                #[cfg(target_os = "macos")]
                {
                    self.menu_sync_key = None;
                }
            }
            ShellEffect::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            ShellEffect::SyntheticInput { window, steps } => {
                let found = if window.as_str() == ardia_ui::little_search::WINDOW_ID {
                    self.little_search
                } else if window.as_str() == crate::synthetic_input::SETTINGS_WINDOW {
                    cx.windows().into_iter().find(|handle| {
                        handle
                            .downcast::<ardia_ui::settings::SettingsWindowView>()
                            .is_some()
                    })
                } else if window.as_str() == crate::synthetic_input::ONBOARDING_WINDOW {
                    cx.windows().into_iter().find(|handle| {
                        handle
                            .downcast::<ardia_ui::onboarding::OnboardingWindowView>()
                            .is_some()
                    })
                } else if window.as_str() == crate::synthetic_input::RECORDING_PILL_WINDOW {
                    cx.windows().into_iter().find(|handle| {
                        handle
                            .downcast::<ardia_ui::report::pill::RecordingPillView>()
                            .is_some()
                    })
                } else {
                    self.coordinator.gpui_window(&window)
                };
                let Some(handle) = found else {
                    log::debug!("synthetic input for {window} has no GPUI window");
                    return;
                };
                if steps
                    .iter()
                    .any(crate::synthetic_input::Step::goes_through_appkit_text_input)
                {
                    let number = handle
                        .update(cx, |_, window, _| {
                            crate::mouse_shortcuts::window_number_of(window)
                        })
                        .ok()
                        .flatten();
                    let Some(number) = number else {
                        log::debug!("synthetic input for {window} has no native window");
                        return;
                    };
                    let carried = crate::counted::carried();
                    cx.spawn(async move |cx| {
                        let _counting = carried.enter();
                        let mut focus_may_have_moved = false;
                        for step in steps {
                            let is_text =
                                matches!(step, crate::synthetic_input::Step::NativeText(_));
                            if is_text && focus_may_have_moved {
                                let (drawn, frame) = futures::channel::oneshot::channel();
                                let asked = handle.update(cx, |_, window, _| {
                                    window.on_next_frame(move |_, _| {
                                        let _ = drawn.send(());
                                    });
                                    window.refresh();
                                });
                                if asked.is_ok() {
                                    let give_up = cx
                                        .background_executor()
                                        .timer(std::time::Duration::from_millis(250));
                                    let _ = futures::future::select(frame, Box::pin(give_up)).await;
                                }
                            }
                            focus_may_have_moved = !is_text;
                            if step.goes_through_appkit_text_input() || step.native().is_some() {
                                if let Some(scroll) = step.native() {
                                    crate::synthetic_input::post_native_scrolls(number, &[scroll]);
                                } else {
                                    crate::synthetic_input::deliver_through_appkit(number, &step);
                                }
                                continue;
                            }
                            let delivered = handle.update(cx, |_, window, cx| match step {
                                crate::synthetic_input::Step::KeyDown(keystroke) => {
                                    window.dispatch_keystroke(keystroke, cx);
                                }
                                other => {
                                    window.dispatch_event(other.into_platform_input(), cx);
                                }
                            });
                            if delivered.is_err() {
                                return;
                            }
                        }
                        let _ = handle.update(cx, |_, window, _| window.refresh());
                    })
                    .detach();
                    return;
                }
                let (native, steps): (Vec<_>, Vec<_>) =
                    steps.into_iter().partition(|step| step.native().is_some());
                let delivered = handle.update(cx, |_, window, cx| {
                    if !native.is_empty()
                        && let Some(number) = crate::mouse_shortcuts::window_number_of(window)
                    {
                        let scrolls: Vec<_> = native.iter().filter_map(|s| s.native()).collect();
                        crate::synthetic_input::post_native_scrolls(number, &scrolls);
                    }
                    for step in steps {
                        match step {
                            crate::synthetic_input::Step::KeyDown(keystroke) => {
                                window.dispatch_keystroke(keystroke, cx);
                            }
                            other => {
                                window.dispatch_event(other.into_platform_input(), cx);
                            }
                        }
                    }
                    window.refresh();
                });
                if delivered.is_err() {
                    log::debug!("synthetic input for {window} found the window closed");
                }
            }
            ShellEffect::RunCommand {
                window,
                window_number,
                command,
                mouse_flags,
            } => {
                let under_pointer = window_number.and_then(|wanted| {
                    let windows = self.coordinator.bridge.lock().gpui.clone();
                    windows.into_iter().find_map(|(id, handle)| {
                        handle
                            .update(cx, |_, window, _| {
                                crate::mouse_shortcuts::window_number_of(window)
                            })
                            .ok()
                            .flatten()
                            .filter(|number| *number == wanted)
                            .map(|_| id)
                    })
                });
                let state = self.coordinator.store().snapshot();
                let Some(window) =
                    crate::mouse_shortcuts::pick_window(under_pointer, Some(window), |id| {
                        state.window(id.as_str()).is_some_and(|w| w.kind.has_tabs())
                    })
                else {
                    return;
                };
                let Some(handle) = self.coordinator.gpui_window(&window) else {
                    return;
                };
                let ran = handle.update(cx, |_, window, cx| {
                    let action = match mouse_flags {
                        Some(flags) => ardia_ui::keybindings::mouse_action_for(&command, flags),
                        None => ardia_ui::keybindings::action_for(&command),
                    };
                    window.dispatch_action(action, cx);
                });
                if ran.is_err() {
                    log::debug!("a mouse shortcut found {window} closed");
                }
            }
            ShellEffect::RunPageShortcut {
                window,
                command,
                hold,
            } => {
                let coordinator = self.coordinator.clone();
                let step = move |step, _: &mut App| coordinator.step_linux_page_hold(hold, step);
                match self.coordinator.gpui_window(&window) {
                    Some(handle) => crate::linux_page_keys::dispatch_page_shortcut(
                        handle,
                        ardia_ui::keybindings::action_for(&command),
                        cx,
                        step,
                    ),
                    None => step(crate::linux_page_keys::HoldStep::Finish, cx),
                }
            }
            ShellEffect::AskControlPeer { question, window } => {
                crate::control_doorbell::present(&self.coordinator, question, window, cx);
            }
            ShellEffect::DismissControlPeer { ask } => crate::control_doorbell::dismiss(ask, cx),
            ShellEffect::SystemContrast(on) => ardia_ui::look::set_system_increase_contrast(on, cx),
            ShellEffect::SystemReduceMotion(on) => cx.set_reduce_motion(on),
            #[cfg(not(target_os = "macos"))]
            ShellEffect::ApplyAppIcon => {
                let coordinator = self.coordinator.weak();
                crate::app_icon_choice::apply_to_windows(cx, move || {
                    if let Some(coordinator) = coordinator.upgrade() {
                        coordinator.effect(ShellEffect::ApplyAppIcon);
                    }
                });
            }
            ShellEffect::ScreenLocked => crate::screen_lock::locked(&self.coordinator, cx),
            ShellEffect::ToggleKeepOnTop { window } => {
                #[cfg(target_os = "macos")]
                {
                    let flipped = self.coordinator.gpui_window(&window).and_then(|handle| {
                        handle
                            .update(cx, |_, window, _| {
                                crate::app_commands::native::toggle_keep_on_top(window)
                            })
                            .ok()
                            .flatten()
                    });
                    if let Some(floating) = flipped {
                        ardia_ui::sidebar::strip_drag::note_window_floating(&window, floating);
                        crate::window_roles::restack_utilities(&self.coordinator, cx);
                    } else {
                        log::debug!("{window} has no native window to keep on top");
                    }
                    self.sync_menu(cx);
                }
                #[cfg(not(target_os = "macos"))]
                let _ = window;
            }
            ShellEffect::MinimizeAll => {
                for handle in cx.windows() {
                    let _ = handle.update(cx, |_, window, _| window.minimize_window());
                }
            }
            ShellEffect::ArrangeInFront => crate::app_commands::arrange_in_front(cx),
            ShellEffect::ToggleLittleSearch => self.toggle_little_search(cx),
            ShellEffect::ShowAbout => {
                crate::app_commands::show_about_panel(self.coordinator.config().background)
            }
            ShellEffect::Quit => match self.mode {
                ShellMode::Hosted => match self.coordinator.engine() {
                    Some(engine) => {
                        if let Err(problem) = engine.quit() {
                            log::warn!("the engine didn't quit: {problem}");
                            cx.quit();
                        }
                    }
                    None => cx.quit(),
                },
                ShellMode::Standalone => cx.quit(),
            },
        }
    }

    #[cfg(target_os = "macos")]
    fn ask_about_quitting_with_downloads(&mut self, count: u32, attempt: u64, cx: &mut App) {
        use ardia_engine::macos::dialogs::Alert;
        let question = DownloadsQuestion::new(count, true);
        let parent = cx.active_window().and_then(|handle| {
            handle
                .update(cx, |_, window, _| {
                    crate::library_actions::sheet_parent(window)
                })
                .ok()
                .flatten()
        });
        let reply = Alert::confirm(
            &question.title,
            &question.detail,
            &question.leave,
            &question.keep,
        )
        .dismissable_as(&crate::close_warnings::quit_question_tag(attempt))
        .show(parent.as_ref());
        let coordinator = self.coordinator.clone();
        self.coordinator.spawn(async move {
            match reply.await {
                Ok(response) if response.dismissed => {
                    ardia_telemetry::counts::count("quit_questions_dismissed");
                    log::info!("the downloads question closed because its quit ended");
                }
                Ok(response) if response.chose(0) => {
                    coordinator.quit_with_downloads_confirmed(attempt)
                }
                _ => coordinator.quit_with_downloads_declined(attempt),
            }
        });
    }

    #[cfg(not(target_os = "macos"))]
    fn ask_about_quitting_with_downloads(&mut self, count: u32, attempt: u64, cx: &mut App) {
        let coordinator = self.coordinator.clone();
        self.ask_about_downloads(
            None,
            DownloadsQuestion::new(count, true),
            true,
            cx,
            move |choice: DownloadsChoice| {
                if choice.leave {
                    coordinator.quit_with_downloads_confirmed(attempt);
                } else {
                    coordinator.quit_with_downloads_declined(attempt);
                }
            },
        );
    }

    fn ask_about_downloads(
        &mut self,
        window: Option<WindowId>,
        question: DownloadsQuestion,
        unanswerable: bool,
        cx: &mut App,
        answer: impl FnOnce(DownloadsChoice) + 'static,
    ) {
        let shown = window
            .and_then(|window| self.coordinator.gpui_window(&window))
            .or_else(|| cx.active_window());
        let prompt = shown.and_then(|handle| {
            handle
                .update(cx, |_, window, cx| question.show(window, cx))
                .ok()
        });
        let carried = crate::counted::carried();
        match prompt {
            Some(prompt) => cx
                .spawn(async move |_| {
                    let choice = match prompt.await {
                        Ok(choice) => DownloadsChoice::chosen(choice == 0),
                        Err(_) => DownloadsChoice::unchosen(false),
                    };
                    let _counting = carried.enter();
                    answer(choice)
                })
                .detach(),
            None => ask_without_a_window(&self.coordinator, question, unanswerable, answer),
        }
    }

    #[cfg(target_os = "linux")]
    fn show_update_notice(
        &mut self,
        notice: crate::linux_update_kind::UpdateNotice,
        carried: crate::counted::Carried,
        cx: &mut App,
    ) {
        let state = self.coordinator.store().snapshot();
        let shown_in = self
            .coordinator
            .focused_window()
            .map(|window| window.as_str().to_owned())
            .unwrap_or_default();
        let palette = move |appearance| ardia_ui::look::Look::new(&state, &shown_in, appearance).p;
        let coordinator = Arc::downgrade(&self.coordinator);
        crate::updater::present_notice(cx, notice, carried, palette, move |url| {
            coordinator
                .upgrade()
                .ok_or_else(|| "Ardia is quitting".to_owned())?
                .open_in_tab_of(None, url)
        });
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
        let background = self.coordinator.config().background
            || (host.is_none() && !self.coordinator.should_focus_browser_window(&window));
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
        crate::window_roles::mark_browser_window(handle, &window, kind, cx);
        self.coordinator
            .register_gpui_window(window.clone(), handle);
        #[cfg(target_os = "macos")]
        if kind == WindowKind::LittleArdia {
            let _ = handle.update(cx, |_, native_window, _| {
                if let Some(native) = crate::window_frames::utility_native(native_window) {
                    crate::native_ui::route_little_zoom(native, &self.coordinator, &window);
                }
            });
        }
        if host.is_none()
            && self
                .coordinator
                .engine()
                .is_some_and(|engine| engine.app_owns_windows())
            && let Ok(Some((native, content))) =
                handle.update(cx, |_, window, _| app_window_surface(window))
        {
            #[cfg(target_os = "windows")]
            crate::page_keys::watch(native.0 as isize, handle, cx.to_async());
            self.coordinator.attach_app_window(&window, native, content);
        }
        let opening = (kind == WindowKind::LittleArdia).then(|| {
            let opening = crate::little_handoff::take_opening(&window);
            if !opening.from_link || opening.return_to.is_some() {
                crate::little_handoff::opened(&window, opening.return_to.as_ref());
            }
            opening
        });
        if self.pending_focus.as_ref() == Some(&window) {
            self.pending_focus = None;
            Self::focus_window(handle, cx);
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

    fn show_utility(&mut self, kind: UtilityWindowKind, activate: bool, cx: &mut App) {
        let background = self.coordinator.config().background;
        let activates = activate && !background;
        if let Some(handle) = self.utility.get(&kind).copied() {
            let _ = handle.update(cx, |_, window, _| {
                crate::window_roles::float_utility(window, kind)
            });
            crate::window_roles::restack_utilities(&self.coordinator, cx);
            crate::window_roles::bring_app_forward(activates, cx);
            if ardia_ui::bring_forward_utility(handle, activates, cx) {
                return;
            }
            self.utility.remove(&kind);
        }
        let ui: Arc<dyn UiHost> = self.coordinator.clone();
        let opening = match kind {
            UtilityWindowKind::Settings => Some(ardia_profile::FrameSlot::Settings),
            UtilityWindowKind::Onboarding => Some(ardia_profile::FrameSlot::Onboarding),
            UtilityWindowKind::Import
            | UtilityWindowKind::Intro
            | UtilityWindowKind::PluginInspector => None,
        }
        .map(ardia_profile::window_opening);
        let opened = match kind {
            UtilityWindowKind::Settings if PLACES_BEFORE_SHOWING => {
                ardia_ui::open_settings_window_unshown(ui, utility_placement(kind), cx)
            }
            UtilityWindowKind::Import if PLACES_BEFORE_SHOWING => {
                ardia_ui::open_import_window_unshown(ui, utility_placement(kind), cx)
            }
            UtilityWindowKind::Settings => ardia_ui::open_settings_window(ui, cx),
            UtilityWindowKind::Import => ardia_ui::open_import_window(ui, cx),
            UtilityWindowKind::Onboarding => ardia_ui::open_onboarding_picker(ui, activates, cx),
            UtilityWindowKind::Intro => ardia_ui::open_intro_window(ui, cx),
            UtilityWindowKind::PluginInspector => ardia_ui::open_plugin_inspector_window(cx),
        };
        if let Some(opening) = opening {
            opening.opened(opened.as_ref().map_or(0, |h| h.window_id().as_u64()));
        }
        let handle = match opened {
            Ok(handle) => {
                crate::window_roles::bring_app_forward(activates, cx);
                let _ = handle.update(cx, |_, window, _| {
                    crate::window_roles::float_utility(window, kind);
                    let placed =
                        crate::window_frames::utility_native(window).is_some_and(|native| {
                            crate::window_frames::place_utility(native, kind, activates)
                        });
                    if !placed {
                        crate::window_frames::remember_utility_frame(window, kind);
                        if activates {
                            window.activate_window();
                        }
                    }
                });
                handle
            }
            Err(problem) => {
                log::info!("ardia-ui didn't open {kind:?} ({problem}), so a placeholder stands in");
                match open_placeholder(cx, &self.coordinator, None, utility::title(kind), None) {
                    Ok(handle) => {
                        let _ = handle.update(cx, |_, window, _| {
                            crate::window_roles::float_utility(window, kind)
                        });
                        handle
                    }
                    Err(problem) => {
                        log::error!("{kind:?} has no window on screen: {problem}");
                        return;
                    }
                }
            }
        };
        #[cfg(target_os = "macos")]
        if kind == UtilityWindowKind::Settings {
            let _ = handle.update(cx, |_, window, _| {
                if let Some(native) = crate::window_frames::utility_native(window) {
                    self.coordinator
                        .register_settings_window(handle.window_id(), native);
                }
            });
        }
        crate::window_roles::restack_utilities(&self.coordinator, cx);
        self.utility.insert(kind, handle);
    }

    #[cfg(target_os = "macos")]
    pub fn menu_rebuilds(&self) -> u64 {
        self.menu_rebuilds
    }

    #[cfg(target_os = "macos")]
    pub fn menu_sync_deferred(&self) -> bool {
        self.menu_sync_deferred
    }

    #[cfg(target_os = "macos")]
    fn menu_sync_key(&self, menu_revision: u64, state: &ardia_state::BrowserState) -> MenuSyncKey {
        let focused_window = crate::menu_bridge::focused_window(state);
        let command_window = self.coordinator.command_window(state);
        let on_top = focused_window
            .as_ref()
            .is_some_and(ardia_ui::sidebar::strip_drag::window_floating);
        let active_tab = command_window
            .as_ref()
            .and_then(|w| state.active_tab(w.as_str()))
            .map(|t| &t.id);
        let peek_tab = command_window
            .as_ref()
            .and_then(|w| state.shown_peek(w.as_str()))
            .map(|card| &card.tab_id);
        let (extension_lists_revision, active_bound, peek_bound, active_reader, peek_reader) = {
            let bridge = self.coordinator.bridge.lock();
            (
                bridge.extension_lists_revision,
                active_tab.is_some_and(|id| bridge.tabs.by_left(id).is_some()),
                peek_tab.is_some_and(|id| bridge.tabs.by_left(id).is_some()),
                active_tab.map(|id| bridge.readers.status(id)),
                peek_tab.map(|id| bridge.readers.status(id)),
            )
        };
        MenuSyncKey {
            menu_revision,
            live_revision: crate::live::hub().map_or(0, |hub| hub.revision()),
            extension_lists_revision,
            shift_layer_epoch: crate::global_hotkey::shift_layer_epoch(),
            focused_window,
            command_window,
            active_tab: active_tab.cloned(),
            settings_is_key: self.coordinator.settings_is_key(),
            on_top,
            active_bound,
            peek_bound,
            active_reader,
            peek_reader,
            locale: ardia_ui::i18n::active(),
        }
    }

    #[cfg(target_os = "macos")]
    fn sync_menu(&mut self, cx: &mut App) {
        self.sync_menu_with(cx, menu::install_hosted);
    }

    #[cfg(target_os = "macos")]
    fn sync_menu_with(
        &mut self,
        cx: &mut App,
        install: impl FnOnce(
            &ardia_engine::macos::menu::MenuBar,
            &ardia_engine::macos::menu::Menu,
            bool,
            &AppCoordinator,
        ) -> bool,
    ) {
        if self.coordinator.is_shutting_down() {
            return;
        }
        use crate::menu_bridge::native;
        let menu_revision = self.coordinator.menu_revision();
        let state = self.coordinator.store().snapshot();
        let key = self.menu_sync_key(menu_revision, &state);
        if self.menu_signature.is_some() && self.menu_sync_key.as_ref() == Some(&key) {
            self.pending_menu = None;
            if !crate::menu_tracking::is_tracking() {
                self.menu_sync_deferred = false;
            }
            return;
        }
        let layer = crate::global_hotkey::live_shift_layer();
        if ardia_ui::keybindings::set_shift_layer(layer.clone(), cx) {
            cx.refresh_windows();
        }
        if crate::menu_tracking::is_tracking() {
            self.menu_sync_deferred = true;
            return;
        }
        let window = key.command_window.as_ref();
        let on_top = key.on_top;
        if self.mode == ShellMode::Hosted
            && self.menu_signature.is_some()
            && !self.menu_idle(&key, cx)
        {
            self.menu_sync_deferred = true;
            return;
        }
        self.pending_menu = None;
        self.menu_sync_deferred = false;
        self.menu_rebuilds = self.menu_rebuilds.wrapping_add(1);
        let mut context = native::menu_context(&state, &self.coordinator.recently_closed());
        context.extensions = self.coordinator.menu_extensions(&state);
        let marks = self.coordinator.menu_marks(&state);
        let coordinator = &self.coordinator;
        let available = |command: &str, arg: Option<&str>| {
            coordinator.command_enabled_in(&state, window, &marks, command, arg)
        };
        let mut titles = self.coordinator.menu_titles(&state);
        let tile_pin = available("togglePin", Some("tile"));
        if tile_pin {
            titles.push(("togglePin:tile", native::TILE_PIN_TITLE));
        }
        let routes_undo = state.settings.undo_reopens_closed_tab;
        if routes_undo {
            titles.push(("undo", "Undo"));
            titles.push(("redo", "Redo"));
        }
        let draws_its_own_menus = self.mode == ShellMode::Standalone;
        let initial_bar = draws_its_own_menus.then(|| native::menu_bar(&context));
        let availability = initial_bar
            .as_ref()
            .map_or(0, |bar| native::availability_signature(bar, &available));
        let signature = native::titled_signature(&context, &titles)
            .wrapping_add(u64::from(on_top))
            .wrapping_add(native::marks_signature(&marks))
            .wrapping_add(availability)
            .wrapping_add(ardia_ui::i18n::active().index() << 48);
        let shortcuts = (!draws_its_own_menus).then(|| ShortcutKey {
            signature: ardia_ui::keybindings::signature(&state),
            shift_layer_epoch: key.shift_layer_epoch,
        });
        let signature = (signature, shortcuts);
        if self.menu_signature == Some(signature) {
            self.menu_sync_key = Some(key);
            return;
        }
        let shortcuts_changed = self.menu_signature.is_none_or(|(_, old)| old != shortcuts);
        let mut bar = initial_bar.unwrap_or_else(|| native::menu_bar(&context));
        native::retitle(&mut bar, &titles);
        crate::app_commands::native::check_command(&mut bar, "toggleKeepOnTop", on_top);
        native::add_tile_pin_item(&mut bar, tile_pin);
        native::apply_marks(&mut bar, &marks);
        if let Some(shortcuts) = shortcuts {
            self.menu_shortcuts.take_if(|(old, _)| *old != shortcuts);
            let (_, map) = self.menu_shortcuts.get_or_insert_with(|| {
                #[cfg(test)]
                {
                    self.shortcut_resolutions += 1;
                }
                (
                    shortcuts,
                    state.shortcut_map_on(ardia_state::shortcuts::Platform::Mac, &layer),
                )
            });
            native::apply_shortcuts_on(&mut bar, map, &layer);
        } else {
            native::apply_availability(&mut bar, &available);
        }
        if routes_undo {
            native::route_undo(&mut bar);
        }
        localize_menus(&mut bar.menus);
        let mut dock = ardia_engine::macos::dock_menu::dock_menu(&context);
        localize_menus(std::slice::from_mut(&mut dock));
        match self.mode {
            ShellMode::Hosted => {
                if !install(&bar, &dock, shortcuts_changed, coordinator) {
                    return;
                }
            }
            ShellMode::Standalone => {
                cx.set_menus(gpui_menus(&bar));
                cx.set_dock_menu(gpui_dock_menu(&dock));
            }
        }
        self.menu_signature = Some(signature);
        self.menu_sync_key = Some(key);
    }

    #[cfg(not(target_os = "macos"))]
    fn sync_menu(&mut self, _: &mut App) {}
}

#[cfg(target_os = "macos")]
fn is_user_titled_command(command: &ardia_engine::macos::menu::CommandItem) -> bool {
    match command.command.as_str() {
        "switchProfile" | "moveTabToProfile" | "openBookmark" | "restoreClosed"
        | "openExtension" => true,
        "moveTabToWindow" => command.arg.as_deref() != Some("new"),
        "newWindow" | "newLittleArdia" => command.arg.is_some(),
        _ => false,
    }
}

#[cfg(target_os = "macos")]
fn localize_menu_list(menus: &mut [ardia_engine::macos::menu::Menu], inside_bookmarks: bool) {
    use ardia_engine::macos::menu::MenuItem;
    let locale = ardia_ui::i18n::active();
    let localize = |title: &mut String| {
        if let Some(found) = ardia_ui::i18n::lookup(locale, title) {
            *title = found.to_owned();
        }
    };
    for menu in menus {
        let is_bookmark_root =
            !inside_bookmarks && matches!(menu.title.as_str(), "Bookmarks Bar" | "Other Bookmarks");
        if !inside_bookmarks {
            localize(&mut menu.title);
        }
        let children_are_bookmarks = inside_bookmarks || is_bookmark_root;
        for item in &mut menu.items {
            match item {
                MenuItem::Command(command) => {
                    if !is_user_titled_command(command) {
                        localize(&mut command.title);
                    }
                }
                MenuItem::Standard(standard) => localize(&mut standard.title),
                MenuItem::Submenu(submenu) => {
                    localize_menu_list(std::slice::from_mut(submenu), children_are_bookmarks);
                }
                MenuItem::Separator => {}
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub fn localize_menus(menus: &mut [ardia_engine::macos::menu::Menu]) {
    if ardia_ui::i18n::active() == ardia_ui::i18n::Locale::English {
        return;
    }
    localize_menu_list(menus, false);
}

#[cfg(target_os = "macos")]
pub fn gpui_dock_menu(menu: &ardia_engine::macos::menu::Menu) -> Vec<gpui::MenuItem> {
    let bar = ardia_engine::macos::menu::MenuBar {
        menus: vec![menu.clone()],
    };
    gpui_menus(&bar)
        .pop()
        .map(|menu| menu.items)
        .unwrap_or_default()
}

#[cfg(target_os = "macos")]
pub fn gpui_menus(bar: &ardia_engine::macos::menu::MenuBar) -> Vec<gpui::Menu> {
    use ardia_engine::macos::menu::{Menu, MenuItem, MenuRole};

    fn items(menu: &Menu) -> Vec<gpui::MenuItem> {
        let mut out = Vec::new();
        for item in &menu.items {
            match item {
                MenuItem::Separator => {
                    if !matches!(out.last(), None | Some(gpui::MenuItem::Separator)) {
                        out.push(gpui::MenuItem::separator());
                    }
                }
                MenuItem::Command(command) if !command.hidden => {
                    out.push(gpui::MenuItem::Action {
                        name: command.title.clone().into(),
                        action: Box::new(MenuCommand {
                            command: command.command.clone(),
                            arg: command.arg.clone(),
                        }),
                        os_action: None,
                        checked: command.checked,
                        disabled: !command.enabled,
                    });
                }
                MenuItem::Standard(standard) if !standard.hidden => {
                    if let Some(command) =
                        crate::menu_bridge::native::standard_command(&standard.action)
                    {
                        out.push(gpui::MenuItem::Action {
                            name: standard.title.clone().into(),
                            action: Box::new(MenuCommand { command, arg: None }),
                            os_action: None,
                            checked: false,
                            disabled: false,
                        });
                    }
                }
                MenuItem::Submenu(submenu) if submenu.role == Some(MenuRole::Services) => {
                    out.push(gpui::MenuItem::os_submenu(
                        submenu.title.clone(),
                        gpui::SystemMenuType::Services,
                    ));
                }
                MenuItem::Submenu(submenu) if !submenu.hidden => {
                    let children = items(submenu);
                    if !children.is_empty() {
                        out.push(gpui::MenuItem::submenu(gpui::Menu {
                            name: submenu.title.clone().into(),
                            items: children,
                            disabled: false,
                            is_windows_menu: false,
                        }));
                    }
                }
                _ => {}
            }
        }
        while matches!(out.last(), Some(gpui::MenuItem::Separator)) {
            out.pop();
        }
        out
    }

    bar.menus
        .iter()
        .filter(|menu| !menu.hidden)
        .map(|menu| gpui::Menu {
            name: menu.title.clone().into(),
            items: items(menu),
            disabled: false,
            is_windows_menu: menu.role == Some(MenuRole::Windows),
        })
        .collect()
}

const PLACES_BEFORE_SHOWING: bool = cfg!(target_os = "macos");

fn utility_placement(kind: UtilityWindowKind) -> ardia_ui::UtilityPlacement {
    #[cfg(target_os = "macos")]
    if let Some(saved) = crate::window_frames::saved_utility_placement(kind) {
        return saved;
    }
    let design = crate::window_frames::aux_sizes(kind).map_or([800.0, 600.0], |(size, _)| size);
    let scale = ardia_ui::scale::current();
    ardia_ui::UtilityPlacement::centered([design[0] * scale, design[1] * scale])
}

pub(crate) const MAX_GPUI_IMAGE_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_GPUI_IMAGE_DIM: u32 = 8192;
pub(crate) const MAX_GPUI_IMAGE_PIXELS: u64 = 16 * 1024 * 1024;
const MAX_IN_FLIGHT_GPUI_HTTP: usize = 16;
const MAX_GPUI_IMAGE_REDIRECTS: usize = 5;
const GPUI_IMAGE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

struct LimiterState {
    active: usize,
    waiters: std::collections::VecDeque<futures::channel::oneshot::Sender<ImageFetchSlot>>,
}

pub(crate) struct ImageFetchLimiter {
    max: usize,
    state: parking_lot::Mutex<LimiterState>,
}

pub(crate) struct ImageFetchSlot {
    limiter: Option<Arc<ImageFetchLimiter>>,
}

impl Drop for ImageFetchSlot {
    fn drop(&mut self) {
        if let Some(limiter) = self.limiter.take() {
            limiter.release();
        }
    }
}

impl ImageFetchLimiter {
    pub(crate) fn new(max: usize) -> Arc<Self> {
        Arc::new(Self {
            max: max.max(1),
            state: parking_lot::Mutex::new(LimiterState {
                active: 0,
                waiters: std::collections::VecDeque::new(),
            }),
        })
    }

    pub(crate) fn acquire(self: &Arc<Self>) -> BoxFuture<'static, ImageFetchSlot> {
        let mut state = self.state.lock();
        if state.active < self.max {
            state.active += 1;
            drop(state);
            let slot = ImageFetchSlot {
                limiter: Some(Arc::clone(self)),
            };
            return async move { slot }.boxed();
        }
        let (tx, rx) = futures::channel::oneshot::channel();
        state.waiters.push_back(tx);
        drop(state);
        let limiter = Arc::clone(self);
        async move {
            match rx.await {
                Ok(slot) => slot,
                Err(_) => limiter.acquire().await,
            }
        }
        .boxed()
    }

    fn release(self: &Arc<Self>) {
        loop {
            let waiter = {
                let mut state = self.state.lock();
                match state.waiters.pop_front() {
                    Some(tx) => Some(tx),
                    None => {
                        state.active = state.active.saturating_sub(1);
                        None
                    }
                }
            };
            let Some(tx) = waiter else {
                return;
            };
            let handoff = ImageFetchSlot {
                limiter: Some(Arc::clone(self)),
            };
            match tx.send(handoff) {
                Ok(()) => return,
                Err(mut returned) => {
                    returned.limiter = None;
                }
            }
        }
    }
}

type ImageClient = Arc<dyn http_client::HttpClient>;

struct BoundedImageHttpClient {
    inner: futures::future::Shared<BoxFuture<'static, ImageClient>>,
    limiter: Arc<ImageFetchLimiter>,
    max_bytes: usize,
    timeout: std::time::Duration,
}

impl BoundedImageHttpClient {
    fn new(init: impl Future<Output = ImageClient> + Send + 'static) -> Self {
        Self {
            inner: init.boxed().shared(),
            limiter: ImageFetchLimiter::new(MAX_IN_FLIGHT_GPUI_HTTP),
            max_bytes: MAX_GPUI_IMAGE_BYTES,
            timeout: GPUI_IMAGE_TIMEOUT,
        }
    }

    #[cfg(test)]
    fn with_limits(inner: ImageClient, max_in_flight: usize, max_bytes: usize) -> Self {
        Self::with_limits_and_timeout(inner, max_in_flight, max_bytes, GPUI_IMAGE_TIMEOUT)
    }

    #[cfg(test)]
    fn with_limits_and_timeout(
        inner: ImageClient,
        max_in_flight: usize,
        max_bytes: usize,
        timeout: std::time::Duration,
    ) -> Self {
        Self {
            limiter: ImageFetchLimiter::new(max_in_flight),
            max_bytes,
            timeout,
            ..Self::new(std::future::ready(inner))
        }
    }
}

pub(crate) fn check_decoded_image_dimensions(bytes: &[u8]) -> anyhow::Result<u64> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    if reader.format().is_some() {
        let (width, height) = reader.into_dimensions()?;
        let pixels = u64::from(width).saturating_mul(u64::from(height));
        if width > MAX_GPUI_IMAGE_DIM
            || height > MAX_GPUI_IMAGE_DIM
            || pixels > MAX_GPUI_IMAGE_PIXELS
        {
            anyhow::bail!("image dimensions {width}x{height} exceed limit");
        }
        return Ok(pixels.saturating_mul(4));
    }
    Ok(bytes.len() as u64)
}

fn validate_redirect_target(
    current: &http_client::Url,
    initial_host: &str,
    location: &str,
) -> anyhow::Result<http_client::Url> {
    let next = current
        .join(location)
        .map_err(|error| anyhow::anyhow!("invalid image redirect target: {error}"))?;
    if !matches!(next.scheme(), "http" | "https") {
        anyhow::bail!("unsupported image redirect scheme");
    }
    if current.scheme() == "https" && next.scheme() == "http" {
        anyhow::bail!("image redirect downgrade refused");
    }
    let next_host = next
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("image redirect missing host"))?;
    if !next_host.eq_ignore_ascii_case(initial_host) {
        anyhow::bail!("cross-host image redirect refused");
    }
    let port_allowed = next.port() == current.port()
        || (current.scheme() == "http"
            && next.scheme() == "https"
            && current.port().is_none()
            && next.port().is_none());
    if !port_allowed {
        anyhow::bail!("cross-port image redirect refused");
    }
    Ok(next)
}

impl http_client::HttpClient for BoundedImageHttpClient {
    fn send(
        &self,
        mut req: Request<AsyncBody>,
    ) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        use http_client::{HttpRequestExt as _, RedirectPolicy};

        let limiter = Arc::clone(&self.limiter);
        let inner = self.inner.clone();
        let max_bytes = self.max_bytes;
        let requested_policy = req
            .extensions()
            .get::<RedirectPolicy>()
            .cloned()
            .unwrap_or(RedirectPolicy::NoFollow);
        req.extensions_mut().insert(RedirectPolicy::NoFollow);
        let max_hops = match requested_policy {
            RedirectPolicy::NoFollow => 0,
            RedirectPolicy::FollowLimit(limit) => (limit as usize).min(MAX_GPUI_IMAGE_REDIRECTS),
            RedirectPolicy::FollowAll => MAX_GPUI_IMAGE_REDIRECTS,
        };
        let effective_timeout = req
            .extensions()
            .get::<http_client::RequestTimeout>()
            .map_or(self.timeout, |given| given.0.min(self.timeout));
        req.extensions_mut()
            .insert(http_client::RequestTimeout(effective_timeout));
        let original_headers = req.headers().clone();
        let mut method = req.method().clone();
        let initial_uri = req.uri().to_string();
        async move {
            let _slot = limiter.acquire().await;
            let fetch_work = async move {
                let mut current_url = http_client::Url::parse(&initial_uri)
                    .map_err(|error| anyhow::anyhow!("invalid image url: {error}"))?;
                if !matches!(current_url.scheme(), "http" | "https") {
                    anyhow::bail!("unsupported image url scheme");
                }
                let initial_host = current_url
                    .host_str()
                    .ok_or_else(|| anyhow::anyhow!("image url missing host"))?
                    .to_ascii_lowercase();
                let inner = inner.await;
                let mut current_req = req;
                let response = {
                    let mut hop = 0usize;
                    loop {
                        let response = inner.send(current_req).await?;
                        let status = response.status();
                        let location = response
                            .headers()
                            .get(http_client::http::header::LOCATION)
                            .and_then(|value| value.to_str().ok())
                            .map(str::to_owned);
                        if status.is_redirection()
                            && let Some(location) = location
                        {
                            if max_hops == 0 {
                                break response;
                            }
                            if hop >= max_hops {
                                anyhow::bail!("too many image redirects");
                            }
                            let next_url =
                                validate_redirect_target(&current_url, &initial_host, &location)?;
                            if matches!(status.as_u16(), 301..=303) {
                                method = http_client::Method::GET;
                            }
                            let mut builder = Request::builder()
                                .method(method.clone())
                                .uri(next_url.as_str())
                                .follow_redirects(RedirectPolicy::NoFollow)
                                .timeout(effective_timeout);
                            if let Some(headers) = builder.headers_mut() {
                                for (name, value) in &original_headers {
                                    headers.append(name.clone(), value.clone());
                                }
                            }
                            current_req = builder.body(AsyncBody::empty())?;
                            current_url = next_url;
                            hop += 1;
                            continue;
                        }
                        break response;
                    }
                };
                if let Some(len) = response
                    .headers()
                    .get(http_client::http::header::CONTENT_LENGTH)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|text| text.trim().parse::<u64>().ok())
                    && len > max_bytes as u64
                {
                    anyhow::bail!("image response exceeds byte limit");
                }
                let (parts, body) = response.into_parts();
                let mut bytes = Vec::new();
                body.take(max_bytes.saturating_add(1) as u64)
                    .read_to_end(&mut bytes)
                    .await?;
                if bytes.len() > max_bytes {
                    anyhow::bail!("image response exceeds byte limit");
                }
                if parts.status.is_success() {
                    check_decoded_image_dimensions(&bytes)?;
                }
                Ok(Response::from_parts(parts, AsyncBody::from(bytes)))
            };
            let deadline = crate::counted::sleep_under("image-fetch-timeout", effective_timeout);
            futures::select! {
                outcome = fetch_work.fuse() => outcome,
                _ = deadline.fuse() => Err(anyhow::anyhow!("image fetch timed out")),
            }
        }
        .boxed()
    }

    fn user_agent(&self) -> Option<&http_client::http::HeaderValue> {
        self.inner.peek().and_then(|client| client.user_agent())
    }

    fn proxy(&self) -> Option<&http_client::Url> {
        self.inner.peek().and_then(|client| client.proxy())
    }
}

pub const WINDOWS_APP_ID: &str = "Ardia.Browser";
pub const WINDOWS_APP_NAME: &str = "Ardia";

pub fn install(
    cx: &mut App,
    coordinator: Arc<AppCoordinator>,
    mut wakes: UnboundedReceiver<()>,
    mode: ShellMode,
) {
    #[cfg(target_os = "windows")]
    cx.set_app_identity(WINDOWS_APP_ID, WINDOWS_APP_NAME);
    let agent = format!("Ardia/{}", crate::cli::current_app_version());
    let executor = cx.background_executor().clone();
    let fallback = cx.http_client();
    cx.set_http_client(Arc::new(BoundedImageHttpClient::new(async move {
        executor
            .spawn(async move {
                reqwest_client::ReqwestClient::user_agent(&agent)
                    .map(|client| Arc::new(client) as ImageClient)
                    .unwrap_or(fallback)
            })
            .await
    })));
    let icons = coordinator.weak();
    ardia_ui::primitives::favicon::start_data_uri_decoder(cx, move |uri, theme| {
        if let Some(app) = icons.upgrade() {
            app.data_icon_ready(uri, theme);
        }
    });
    prewarm_ui_fonts(cx);
    if let Some(dir) = coordinator.config().data_dir.as_deref() {
        crate::symbols::warm_from_last_launch(dir);
    }
    let executor = cx.foreground_executor().clone();
    coordinator.attach_spawner(move |task| executor.spawn(task).detach());
    #[cfg(target_os = "macos")]
    if mode == ShellMode::Standalone {
        bind_menu_keys(cx);
    }
    #[cfg(target_os = "linux")]
    ardia_ui::alert::install_prompt_builder(cx);
    ardia_ui::bind_global_keybindings(cx);
    crate::text_services::install(cx, coordinator.clone());
    #[cfg(target_os = "macos")]
    crate::scripting::mac::install(cx, coordinator.clone());
    crate::profiling::observe_keys(cx);
    crate::pip_activation::install(&coordinator);
    crate::system_contrast::install(cx, &coordinator);
    crate::screen_lock::install(&coordinator);
    crate::link_activation::install(&coordinator);
    crate::little_handoff::install(&coordinator);
    crate::updater::start_for(&coordinator);
    crate::menu_tracking::install(&coordinator);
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
    coordinator.show_windows_before_tabs();
    coordinator.start();
    let opened_first = shell.run_pump(cx);
    cx.spawn(async move |cx| {
        if opened_first {
            cx.background_executor().timer(FIRST_FRAME_TURN).await;
        }
        loop {
            if cx.update(|cx| shell.run_pump(cx)) {
                cx.background_executor().timer(FIRST_FRAME_TURN).await;
                continue;
            }
            #[cfg(target_os = "macos")]
            let awake = shell
                .wait_for_pump(&mut wakes, |shell| cx.update(|cx| shell.sync_menu(cx)))
                .await;
            #[cfg(not(target_os = "macos"))]
            let awake = futures::StreamExt::next(&mut wakes).await.is_some();
            if !awake {
                break;
            }
            while wakes.try_recv().is_ok() {}
        }
    })
    .detach();
}

fn prewarm_ui_fonts(cx: &App) {
    let text = cx.text_system().clone();
    cx.background_executor()
        .spawn(async move {
            let tabular = gpui::FontFeatures(Arc::new(vec![("tnum".into(), 1)]));
            let weights = [
                gpui::FontWeight::EXTRA_LIGHT,
                gpui::FontWeight::LIGHT,
                gpui::FontWeight::NORMAL,
                gpui::FontWeight::MEDIUM,
                gpui::FontWeight::SEMIBOLD,
                gpui::FontWeight::BOLD,
            ];
            let plain = gpui::font(ardia_ui::look::ui_font());
            let mono = gpui::font(ardia_ui::look::mono_font());
            let mut fonts: Vec<gpui::Font> = [tabular, plain.features.clone()]
                .into_iter()
                .flat_map(|features| {
                    let plain = plain.clone();
                    weights.into_iter().map(move |weight| gpui::Font {
                        weight,
                        features: features.clone(),
                        ..plain.clone()
                    })
                })
                .collect();
            fonts.push(mono);
            text.prewarm_fonts(&fonts);
            let wordmark = gpui::Font {
                weight: gpui::FontWeight::EXTRA_LIGHT,
                ..plain.clone()
            };
            let tagline = gpui::Font {
                weight: gpui::FontWeight::LIGHT,
                ..plain.clone()
            };
            let button = gpui::Font {
                weight: gpui::FontWeight::MEDIUM,
                ..plain
            };
            let _ = text.layout_width(text.resolve_font(&wordmark), gpui::px(64.), 'A');
            let _ = text.layout_width(text.resolve_font(&tagline), gpui::px(17.), 'Y');
            let _ = text.layout_width(text.resolve_font(&button), gpui::px(13.), 'S');
        })
        .detach();
}

fn follow_platform_focus(coordinator: &AppCoordinator, cx: &App) {
    let active = cx.active_window();
    #[cfg(any(target_os = "linux", windows))]
    if let Some(hub) = crate::calendar::hub() {
        hub.note_app_active(coordinator.config().background || active.is_some());
    }
    let browser = active.and_then(|handle| coordinator.state_window_for_gpui(handle.window_id()));
    coordinator.follow_platform_focus(browser.as_ref());
}

#[derive(Clone, Copy, Debug)]
struct DownloadsChoice {
    leave: bool,
    chosen: bool,
}

impl DownloadsChoice {
    fn chosen(leave: bool) -> Self {
        Self {
            leave,
            chosen: true,
        }
    }

    fn unchosen(leave: bool) -> Self {
        Self {
            leave,
            chosen: false,
        }
    }
}

#[cfg(target_os = "macos")]
fn dismiss_quit_question(attempt: u64) {
    let tag = crate::close_warnings::quit_question_tag(attempt);
    if let Err(problem) = ardia_engine::macos::dialogs::Alert::dismiss(&tag) {
        log::warn!("the question for quit {attempt} couldn't close: {problem}");
    }
}

#[cfg(not(target_os = "macos"))]
fn dismiss_quit_question(_: u64) {}

#[cfg(target_os = "macos")]
fn ask_without_a_window(
    coordinator: &AppCoordinator,
    question: DownloadsQuestion,
    _: bool,
    answer: impl FnOnce(DownloadsChoice) + 'static,
) {
    use ardia_engine::macos::dialogs::Alert;
    let reply = Alert::confirm(
        &question.title,
        &question.detail,
        &question.leave,
        &question.keep,
    )
    .show(None);
    coordinator.spawn(async move {
        answer(match reply.await {
            Ok(choice) => DownloadsChoice::chosen(choice.chose(0)),
            Err(_) => DownloadsChoice::unchosen(false),
        });
    });
}

#[cfg(not(target_os = "macos"))]
fn ask_without_a_window(
    _: &AppCoordinator,
    _: DownloadsQuestion,
    unanswerable: bool,
    answer: impl FnOnce(DownloadsChoice) + 'static,
) {
    log::warn!("there's no window to ask about the downloads in");
    answer(DownloadsChoice::unchosen(unanswerable));
}

#[cfg(target_os = "macos")]
fn bind_menu_keys(cx: &mut App) {
    use crate::menu_bridge::native;
    let bar = native::menu_bar(&ardia_engine::macos::menu::MenuContext {
        app_name: "Ardia".into(),
        ..Default::default()
    });
    let mut bindings = Vec::new();
    for (command, arg, keys) in native::commands_with_keys(&bar) {
        match gpui::KeyBinding::load(
            &keys,
            Box::new(MenuCommand { command, arg }),
            None,
            false,
            None,
            cx,
        ) {
            Ok(binding) => bindings.push(binding),
            Err(problem) => log::debug!("{keys} isn't a GPUI keystroke: {problem:?}"),
        }
    }
    cx.bind_keys(bindings);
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

    pub fn reopen(&self, cx: &mut gpui::App) {
        crate::link_activation::reopened();
        let browser_shown = self.browser_window_shown(cx, shown_on_this_space);
        self.dock_clicked(browser_shown, || {
            shown_windows().iter().any(floats_over_the_app)
        });
    }

    pub fn dock_clicked(&self, browser_shown: bool, past_floating: impl FnOnce() -> bool) {
        if !browser_shown {
            self.reopen_from_dock(past_floating());
        }
    }

    fn browser_window_shown(
        &self,
        cx: &mut gpui::App,
        shown: impl Fn(&mut gpui::Window) -> bool,
    ) -> bool {
        self.browser_window_handles().into_iter().any(|handle| {
            handle
                .update(cx, |_, window, _| shown(window))
                .unwrap_or(false)
        })
    }

    fn browser_window_handles(&self) -> Vec<gpui::AnyWindowHandle> {
        let state = self.store().snapshot();
        self.bridge
            .lock()
            .gpui
            .iter()
            .filter(|(window, _)| {
                state
                    .window(window.as_str())
                    .is_some_and(|w| w.kind.has_tabs())
            })
            .map(|(_, handle)| *handle)
            .collect()
    }

    pub fn reopen_from_dock(&self, past_floating: bool) {
        ardia_telemetry::counts::count("dock_reopens");
        if past_floating {
            ardia_telemetry::counts::count("dock_reopens_past_floating");
        }
        let state = self.store().snapshot();
        let shown = state
            .focus_order
            .iter()
            .find(|w| state.window(w.as_str()).is_some_and(|w| w.kind.has_tabs()))
            .cloned();
        match shown {
            Some(window) => self.effect(ShellEffect::FocusWindow { window }),
            None => {
                self.open_last_window_or_new(crate::last_window::LastWindowSource::Dock);
                self.mark_dirty();
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShownWindow {
    pub visible: bool,
    pub miniaturized: bool,
    pub on_active_space: bool,
    pub panel: bool,
    pub ours: bool,
    pub child: bool,
    pub level: isize,
}

pub const FLOATING_WINDOW_LEVEL: isize = 3;

pub fn floats_over_the_app(window: &ShownWindow) -> bool {
    window.visible
        && !window.miniaturized
        && window.on_active_space
        && !window.panel
        && !window.ours
        && !window.child
        && window.level >= FLOATING_WINDOW_LEVEL
}

#[cfg(target_os = "macos")]
fn shown_windows() -> Vec<ShownWindow> {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{class, msg_send};

    let app: Option<Retained<AnyObject>> =
        unsafe { msg_send![class!(NSApplication), sharedApplication] };
    let Some(app) = app else {
        return Vec::new();
    };
    let list: Option<Retained<AnyObject>> = unsafe { msg_send![&*app, windows] };
    let Some(list) = list else {
        return Vec::new();
    };
    let count: usize = unsafe { msg_send![&*list, count] };
    (0..count)
        .filter_map(|index| {
            let window: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*list, objectAtIndex: index] };
            let window = window?;
            let class: &AnyClass = window.class();
            let parent: *mut AnyObject = unsafe { msg_send![&*window, parentWindow] };
            let flag = |value: Bool| value.as_bool();
            Some(ShownWindow {
                visible: flag(unsafe { msg_send![&*window, isVisible] }),
                miniaturized: flag(unsafe { msg_send![&*window, isMiniaturized] }),
                on_active_space: flag(unsafe { msg_send![&*window, isOnActiveSpace] }),
                panel: flag(unsafe { msg_send![&*window, isKindOfClass: class!(NSPanel)] }),
                ours: class.name().to_bytes().starts_with(b"GPUI"),
                child: !parent.is_null(),
                level: unsafe { msg_send![&*window, level] },
            })
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn shown_windows() -> Vec<ShownWindow> {
    Vec::new()
}

fn restore_minimized(window: &mut gpui::Window) {
    #[cfg(target_os = "macos")]
    if let Some(native) = crate::window_frames::utility_native(window) {
        crate::window_frames::restore_minimized(native);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}

#[cfg(target_os = "macos")]
fn shown_on_this_space(window: &mut gpui::Window) -> bool {
    use objc2::msg_send;
    use objc2::runtime::{AnyObject, Bool};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return false;
    };
    let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
    let ns_window: *mut AnyObject = unsafe { msg_send![view, window] };
    if ns_window.is_null() {
        return false;
    }
    let flag = |value: Bool| value.as_bool();
    flag(unsafe { msg_send![ns_window, isVisible] })
        && !flag(unsafe { msg_send![ns_window, isMiniaturized] })
        && flag(unsafe { msg_send![ns_window, isOnActiveSpace] })
}

#[cfg(not(target_os = "macos"))]
fn shown_on_this_space(_window: &mut gpui::Window) -> bool {
    true
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn app_window_surface(
    window: &mut gpui::Window,
) -> Option<(ardia_engine::NativeWindowHandle, ardia_engine::Rect)> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let native: u64 = match handle.as_raw() {
        #[cfg(target_os = "windows")]
        RawWindowHandle::Win32(win32) => win32.hwnd.get() as u64,
        #[cfg(target_os = "linux")]
        RawWindowHandle::Xlib(xlib) => xlib.window,
        #[cfg(target_os = "linux")]
        RawWindowHandle::Xcb(xcb) => u64::from(xcb.window.get()),
        #[cfg(target_os = "linux")]
        RawWindowHandle::Wayland(wayland) => wayland.surface.as_ptr() as usize as u64,
        _ => return None,
    };
    let size = window.viewport_size();
    Some((
        ardia_engine::NativeWindowHandle(native as usize as *mut std::ffi::c_void),
        ardia_engine::Rect::new(
            0.0,
            0.0,
            f64::from(f32::from(size.width)),
            f64::from(f32::from(size.height)),
        ),
    ))
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn app_window_surface(
    _window: &mut gpui::Window,
) -> Option<(ardia_engine::NativeWindowHandle, ardia_engine::Rect)> {
    None
}

#[cfg(test)]
mod tests {
    use super::DownloadsQuestion;

    #[test]
    fn windows_claims_its_app_id_before_any_window_opens() {
        assert_eq!(super::WINDOWS_APP_ID, "Ardia.Browser");
        let shell = include_str!("shell.rs");
        let install = &shell[shell.find(concat!("pub fn ", "install(")).expect("install")..];
        let claim = install
            .find(concat!(
                "cx.set_app_identity(",
                "WINDOWS_APP_ID, WINDOWS_APP_NAME)"
            ))
            .expect("install claims the Windows app id");
        let first_line = install.find(") {\n").expect("the body") + 4;
        assert!(
            install[first_line..claim]
                .trim()
                .starts_with(concat!("#[cfg(target_os = ", "\"windows\")]")),
            "the app id is the first thing install sets, before any window or icon"
        );
    }

    #[test]
    fn only_a_shown_floating_window_that_is_not_ardias_own_counts_as_floating() {
        use super::{ShownWindow, floats_over_the_app};
        let video = ShownWindow {
            visible: true,
            on_active_space: true,
            level: 3,
            ..ShownWindow::default()
        };
        assert!(floats_over_the_app(&video));
        for not in [
            ShownWindow {
                visible: false,
                ..video
            },
            ShownWindow {
                miniaturized: true,
                ..video
            },
            ShownWindow {
                on_active_space: false,
                ..video
            },
            ShownWindow {
                panel: true,
                ..video
            },
            ShownWindow {
                ours: true,
                ..video
            },
            ShownWindow {
                child: true,
                ..video
            },
            ShownWindow { level: 0, ..video },
        ] {
            assert!(!floats_over_the_app(&not), "{not:?}");
        }
    }

    #[test]
    fn launch_cards_are_the_active_tabs_of_the_windows_there_at_start() {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::Action;
        use ardia_state::windows::WindowKind;
        use ardia_ui::host::UiHost;

        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("launch-cards"),
        ));
        let open = |store: &Arc<ardia_state::BrowserStore>| {
            store
                .dispatch(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: None,
                    frame: None,
                })
                .expect("a window");
            let state = store.snapshot();
            let window = state.window_order.last().expect("opened").clone();
            state
                .active_tab(window.as_str())
                .expect("its card")
                .id
                .clone()
        };
        let restored = open(&store);
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app =
            crate::AppCoordinator::new(store.clone(), engine, crate::CoordinatorConfig::default());
        let later = open(&store);
        assert!(app.is_launch_card(&restored));
        assert!(
            !app.is_launch_card(&later),
            "a window opened after start, like the one onboarding opens, is not a launch window"
        );
    }

    #[test]
    fn a_dock_click_over_a_floating_video_is_counted_apart() {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};

        let _started = crate::telemetry::test_client::start_isolated(true);
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("dock-floating"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.dock_clicked(false, || true);
        app.dock_clicked(false, || false);
        app.dock_clicked(true, || {
            panic!("a shown browser window ends the click first")
        });
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(counts["dock_reopens"], 2);
        assert_eq!(counts["dock_reopens_past_floating"], 1);
    }

    #[test]
    fn a_dock_click_with_only_a_minimized_main_window_brings_that_window_back() {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::actions::Action;

        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("dock-minimized"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app =
            crate::AppCoordinator::new(store.clone(), engine, crate::CoordinatorConfig::default());
        app.dispatch_action(Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .unwrap();
        let state = store.snapshot();
        let main = state
            .focus_order
            .iter()
            .find(|window| {
                state
                    .window(window.as_str())
                    .is_some_and(|w| w.kind.has_tabs())
            })
            .cloned()
            .expect("a main window");
        app.take_effects();
        app.dock_clicked(false, || false);
        let effects = app.take_effects();
        assert!(
            effects.iter().any(|effect| matches!(
                effect,
                crate::ShellEffect::FocusWindow { window } if *window == main
            )),
            "{effects:?}"
        );
        app.dock_clicked(true, || false);
        assert!(app.take_effects().is_empty());
    }

    #[gpui::test]
    fn a_shown_settings_window_never_stands_in_for_a_minimized_or_closed_browser_window(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::actions::Action;

        struct Blank;
        impl gpui::Render for Blank {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl gpui::IntoElement {
                gpui::div()
            }
        }

        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("dock-settings"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app =
            crate::AppCoordinator::new(store.clone(), engine, crate::CoordinatorConfig::default());
        app.dispatch_action(Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .unwrap();
        let state = store.snapshot();
        let main = state
            .focus_order
            .iter()
            .find(|window| {
                state
                    .window(window.as_str())
                    .is_some_and(|w| w.kind.has_tabs())
            })
            .cloned()
            .expect("a main window");
        let browser: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        let settings: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        app.bridge.lock().gpui.insert(main.clone(), browser);
        let only_settings = move |window: &mut gpui::Window| window.window_handle() == settings;
        let only_browser = move |window: &mut gpui::Window| window.window_handle() == browser;

        assert!(cx.update(|cx| app.browser_window_shown(cx, only_browser)));
        assert!(!cx.update(|cx| app.browser_window_shown(cx, only_settings)));
        app.take_effects();
        cx.update(|cx| {
            let shown = app.browser_window_shown(cx, only_settings);
            app.dock_clicked(shown, || false);
        });
        let effects = app.take_effects();
        assert!(
            effects.iter().any(|effect| matches!(
                effect,
                crate::ShellEffect::FocusWindow { window } if *window == main
            )),
            "a minimized browser window comes back while Settings is up: {effects:?}"
        );

        cx.update(|cx| browser.update(cx, |_, window, _| window.remove_window()))
            .unwrap();
        cx.run_until_parked();
        assert!(
            !cx.update(|cx| app.browser_window_shown(cx, |_| true)),
            "with the browser window closed, a shown Settings window is not a browser window"
        );
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn the_shell_follows_interface_size_before_any_window_draws(cx: &mut gpui::TestAppContext) {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::actions::Action;
        use ardia_state::settings::SettingsPatch;

        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("set-s17"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        ardia_ui::scale::set(1.0);
        let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
        app.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("interfaceScale", 1.25),
            from_sync: false,
        })
        .expect("saved");
        cx.update(|cx| shell.follow_interface_scale(cx));
        assert_eq!(shell.interface_scale, 1.25);
        assert_eq!(ardia_ui::scale::current(), 1.25);
        ardia_ui::scale::set(1.0);
    }

    #[gpui::test]
    fn the_last_window_quits_only_when_no_window_opened_before_the_check_ran(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::actions::Action;

        use crate::ShellEffect;

        struct Blank;
        impl gpui::Render for Blank {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl gpui::IntoElement {
                gpui::div()
            }
        }

        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("w7140-race"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.open_home_window_now(None);
        let main = app.store().snapshot().window_order[0].clone();
        let browser: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        app.bridge.lock().gpui.insert(main.clone(), browser);
        let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
        assert_eq!(shell.quits_with_last_window, !cfg!(target_os = "macos"));
        shell.quits_with_last_window = true;
        cx.update(|cx| super::watch_closed_windows(app.clone(), cx));
        let run_out_checks = |shell: &mut super::Shell, cx: &mut gpui::TestAppContext| {
            let ran_out: Vec<ShellEffect> = app
                .take_effects()
                .into_iter()
                .filter(|effect| *effect == ShellEffect::WindowsRanOut)
                .collect();
            let checks = ran_out.len();
            cx.update(|cx| {
                for effect in ran_out {
                    shell.apply(effect, cx);
                }
            });
            checks
        };

        app.dispatch_quietly(Action::CloseWindow { window: main });
        cx.update(|cx| browser.update(cx, |_, window, _| window.remove_window()))
            .unwrap();
        cx.run_until_parked();
        let settings: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        assert_eq!(run_out_checks(&mut shell, cx), 1);
        assert!(
            !app.take_effects().contains(&ShellEffect::Quit),
            "Settings opened after the browser window closed, so Ardia stays"
        );

        cx.update(|cx| settings.update(cx, |_, window, _| window.remove_window()))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(run_out_checks(&mut shell, cx), 1);
        assert!(app.take_effects().contains(&ShellEffect::Quit));
    }

    #[gpui::test]
    fn only_the_mac_shell_keeps_running_once_the_last_window_closes(cx: &mut gpui::TestAppContext) {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::actions::Action;

        use crate::ShellEffect;

        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("w7687-default"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.open_home_window_now(None);
        let main = app.store().snapshot().window_order[0].clone();
        app.dispatch_quietly(Action::CloseWindow { window: main });
        app.take_effects();
        let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);

        app.effect(ShellEffect::WindowsRanOut);
        cx.update(|cx| {
            let _ = shell.run_pump(cx);
        });

        assert_eq!(
            app.take_effects().contains(&ShellEffect::Quit),
            !cfg!(target_os = "macos"),
            "Windows and Linux quit with their last window, the Mac keeps its dock"
        );
    }

    #[gpui::test]
    fn a_relaunch_in_the_same_pump_as_the_last_window_closing_opens_a_window(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, EngineEvent, MockBrowserEngine};
        use ardia_state::actions::Action;

        use crate::ShellEffect;

        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("w7687-relaunch"),
        ));
        let mock = Arc::new(MockBrowserEngine::started());
        let engine: Arc<dyn BrowserEngine> = mock.clone();
        let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.open_home_window_now(None);
        let main = app.store().snapshot().window_order[0].clone();
        app.dispatch_quietly(Action::CloseWindow { window: main });
        app.take_effects();
        let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
        shell.quits_with_last_window = true;

        app.effect(ShellEffect::WindowsRanOut);
        mock.emit(EngineEvent::WindowRequested);
        cx.update(|cx| {
            let _ = shell.run_pump(cx);
        });

        assert!(
            !app.is_shutting_down(),
            "the relaunch the engine already answered keeps Ardia running"
        );
        assert!(!app.take_effects().contains(&ShellEffect::Quit));
        assert_eq!(app.store().snapshot().windows.len(), 1);
    }

    #[gpui::test]
    fn presenting_the_first_window_leaves_activation_to_the_launcher(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};

        struct Blank;
        impl gpui::Render for Blank {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl gpui::IntoElement {
                gpui::div()
            }
        }

        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("w90-focus"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.dispatch_action(ardia_state::actions::Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .expect("opened");
        let focused = app
            .store()
            .snapshot()
            .focus_order
            .first()
            .cloned()
            .expect("a fresh session has a window");
        assert_eq!(
            app.present_window(&focused),
            crate::coordinator::Presentation::Activate
        );
        let mut shell = super::Shell::new(app, super::ShellMode::Standalone);
        let handle: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        cx.update(|cx| shell.present(&focused, handle, None, cx));
        cx.run_until_parked();
        assert_eq!(
            cx.app_activations(),
            Vec::<bool>::new(),
            "a launch with open -g stays in the background, as the old app did"
        );
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn a_focus_effect_activates_ardia_and_selects_its_destination(cx: &mut gpui::TestAppContext) {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::{BrowserState, BrowserStore, ids::IdGen};
        use ardia_ui::UiHost;
        use std::sync::Arc;

        struct Blank;
        impl gpui::Render for Blank {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl gpui::IntoElement {
                gpui::div()
            }
        }

        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            IdGen::with_launch("explicit-focus"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        let window = ardia_state::WindowId::new("target");
        let handle: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        app.register_gpui_window(window.clone(), handle);
        let other: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        let mut shell = super::Shell::new(app, super::ShellMode::Standalone);
        cx.update(|cx| {
            other
                .update(cx, |_, window, _| window.activate_window())
                .unwrap();
            assert_eq!(cx.active_window(), Some(other));
            shell.apply(crate::ShellEffect::FocusWindow { window }, cx);
            assert_eq!(cx.active_window(), Some(handle));
        });
        assert_eq!(cx.app_activations(), vec![true]);
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn a_dock_click_brings_back_and_activates_the_browser_window_that_is_not_shown(
        cx: &mut gpui::TestAppContext,
    ) {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::{BrowserState, BrowserStore, ids::IdGen};
        use ardia_ui::UiHost;
        use std::sync::Arc;

        struct Blank;
        impl gpui::Render for Blank {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl gpui::IntoElement {
                gpui::div()
            }
        }

        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            IdGen::with_launch("dock-reopened"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.dispatch_action(ardia_state::actions::Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .unwrap();
        let main = app
            .store()
            .snapshot()
            .focus_order
            .first()
            .cloned()
            .expect("a main window");
        let browser: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        app.register_gpui_window(main.clone(), browser);
        let other: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
        cx.update(|cx| {
            other
                .update(cx, |_, window, _| window.activate_window())
                .unwrap();
            app.take_effects();
            shell.apply(crate::ShellEffect::DockReopened, cx);
            let effects = app.take_effects();
            assert!(
                effects.contains(&crate::ShellEffect::FocusWindow {
                    window: main.clone()
                }),
                "{effects:?}"
            );
            for effect in effects {
                shell.apply(effect, cx);
            }
            assert_eq!(cx.active_window(), Some(browser));
        });
        assert_eq!(cx.app_activations(), vec![true]);
    }

    #[gpui::test]
    fn the_intro_handoff_never_activates_ardia_even_once_the_intro_has_closed(
        cx: &mut gpui::TestAppContext,
    ) {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::{BrowserState, BrowserStore, ids::IdGen};
        use ardia_ui::UiHost;
        use ardia_ui::host::UtilityWindowKind;
        use std::sync::Arc;

        struct Blank;
        impl gpui::Render for Blank {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl gpui::IntoElement {
                gpui::div()
            }
        }

        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            IdGen::with_launch("intro-handoff"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        assert!(!app.config().background);
        let intro: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        let onboarding: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        let settings: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        let in_use: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
        shell.utility.insert(UtilityWindowKind::Intro, intro);
        shell
            .utility
            .insert(UtilityWindowKind::Onboarding, onboarding);
        shell.utility.insert(UtilityWindowKind::Settings, settings);
        app.open_onboarding_picker();
        let handoff = app.take_effects();
        assert_eq!(handoff, vec![crate::ShellEffect::OpenOnboardingPicker]);
        intro
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(!cx.windows().contains(&intro));
            in_use
                .update(cx, |_, window, _| window.activate_window())
                .unwrap();
            for effect in handoff {
                shell.apply(effect, cx);
            }
            assert_eq!(
                cx.active_window(),
                Some(in_use),
                "the automatic handoff from Intro never activates the onboarding window"
            );
        });
        assert_eq!(
            cx.app_activations(),
            Vec::<bool>::new(),
            "the automatic handoff from Intro never pulls Ardia in front of the app in use"
        );
        cx.update(|cx| {
            shell.apply(
                crate::ShellEffect::OpenUtility(UtilityWindowKind::Settings),
                cx,
            );
            assert_eq!(cx.active_window(), Some(settings));
        });
        assert_eq!(cx.app_activations(), vec![true]);
    }

    #[gpui::test]
    fn closing_a_little_ardia_placeholder_stops_counting_it_as_floating(
        cx: &mut gpui::TestAppContext,
    ) {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::{BrowserState, BrowserStore, ids::IdGen};
        use ardia_ui::sidebar::strip_drag::{note_window_floating, window_floating};
        use std::sync::Arc;

        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            IdGen::with_launch("little-placeholder"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        let little = ardia_state::WindowId::new("little-placeholder");
        let handle = cx
            .update(|cx| {
                super::open_placeholder(cx, &app, Some(little.clone()), "Little Ardia", None)
            })
            .expect("a placeholder window");
        note_window_floating(&little, true);
        assert!(window_floating(&little));
        handle
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        assert!(
            !window_floating(&little),
            "a closed placeholder must not keep its window id in floating tracking"
        );
    }

    #[test]
    fn the_downloads_question_names_what_cancels_them() {
        let closing = DownloadsQuestion::new(1, false);
        assert_eq!(closing.title, "Close and cancel downloads?");
        assert_eq!(
            closing.detail,
            "A download is still in progress. Closing the window cancels it."
        );
        assert_eq!(closing.keep, "Keep Downloading");
        let quitting = DownloadsQuestion::new(3, true);
        let (word, verb) = if cfg!(target_os = "windows") {
            ("Exit", "exit")
        } else {
            ("Quit", "quit")
        };
        assert_eq!(quitting.leave, word);
        assert_eq!(quitting.keep, "Cancel");
        assert_eq!(
            quitting.title,
            format!("Are you sure you want to {verb} Ardia?")
        );
        assert_eq!(
            quitting.detail,
            format!(
                "You have 3 downloads in progress. If you {verb} now, these downloads will be cancelled."
            )
        );
        assert_eq!(
            DownloadsQuestion::new(1, true).detail,
            format!(
                "You have 1 download in progress. If you {verb} now, this download will be cancelled."
            )
        );
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn opening_during_the_pump_leaves_menu_sync_for_the_next_turn(cx: &mut gpui::TestAppContext) {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
        app.take_effects();
        let window = app.store().snapshot().window_order[0].clone();
        app.post(move |app| {
            app.effect(super::ShellEffect::OpenBrowserWindow {
                window,
                kind: ardia_state::windows::WindowKind::Main,
                host: None,
            });
        });
        assert!(cx.update(|cx| shell.run_pump(cx)));
        assert_eq!(shell.menu_rebuilds(), 0);
        assert!(!cx.update(|cx| shell.run_pump(cx)));
        assert_eq!(shell.menu_rebuilds(), 1);
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn hosted_menu_coalesces_switches_and_reuses_only_current_shortcuts(
        cx: &mut gpui::TestAppContext,
    ) {
        use ardia_state::actions::{Action, PageUpdate};
        use ardia_state::settings::SettingsPatch;
        use std::time::Duration;

        let _scope = crate::control_scope::ControlScope::isolated();
        let world = crate::tab_lifecycle::tests::World::new(10);
        let app = &world.app;
        let mut shell = super::Shell::new(app.clone(), super::ShellMode::Hosted);
        let installs = std::cell::Cell::new(0);
        let sync = |shell: &mut super::Shell, cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                shell.sync_menu_with(cx, |bar, _, changed, _| {
                    assert_eq!(changed, installs.get() != 1);
                    let stop = bar
                        .commands()
                        .into_iter()
                        .find(|item| item.command == "stop")
                        .unwrap();
                    assert_eq!(stop.enabled, installs.get() > 0);
                    installs.set(installs.get() + 1);
                    true
                })
            });
            cx.run_until_parked();
        };
        let (sender, mut wakes) = futures::channel::mpsc::unbounded();
        let flush = |shell: &mut super::Shell,
                     cx: &mut gpui::TestAppContext,
                     wakes: &mut super::UnboundedReceiver<()>| {
            use futures::FutureExt as _;
            shell
                .wait_for_pump(wakes, |shell| sync(shell, cx))
                .now_or_never()
        };
        let advance = |cx: &mut gpui::TestAppContext, ms| {
            cx.executor().advance_clock(Duration::from_millis(ms));
            cx.run_until_parked();
        };
        sync(&mut shell, cx);
        assert_eq!(installs.get(), 1);
        for (i, tab) in world.hidden.into_iter().enumerate() {
            app.dispatch_quietly(Action::UpdatePage {
                tab: tab.clone(),
                update: PageUpdate {
                    loading: Some(i % 2 == 1),
                    ..PageUpdate::default()
                },
            });
            app.dispatch_action(Action::ActivateTab { tab }).unwrap();
            sync(&mut shell, cx);
            advance(cx, 40);
            assert_eq!(flush(&mut shell, cx, &mut wakes), None);
        }
        advance(cx, 109);
        assert_eq!(flush(&mut shell, cx, &mut wakes), None);
        assert_eq!(installs.get(), 1);
        advance(cx, 1);
        sender.unbounded_send(()).unwrap();
        assert_eq!(flush(&mut shell, cx, &mut wakes), Some(true));
        assert_eq!(installs.get(), 1);
        assert_eq!(flush(&mut shell, cx, &mut wakes), None);
        assert_eq!(installs.get(), 2);
        assert_eq!(shell.shortcut_resolutions, 1);
        app.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("shortcuts", serde_json::json!({"newTab": [""]})),
            from_sync: false,
        })
        .unwrap();
        sync(&mut shell, cx);
        advance(cx, 50);
        assert_eq!(flush(&mut shell, cx, &mut wakes), None);
        assert_eq!(shell.shortcut_resolutions, 2);
        assert!(
            shell
                .menu_shortcuts
                .as_ref()
                .unwrap()
                .1
                .bindings("newTab")
                .is_empty()
        );
        crate::global_hotkey::input_source_changed(app);
        sync(&mut shell, cx);
        advance(cx, 50);
        assert_eq!(flush(&mut shell, cx, &mut wakes), None);
        assert_eq!(shell.shortcut_resolutions, 3);
        assert_eq!(installs.get(), 4);
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn a_pump_coalesces_tab_switches_into_the_final_tabs_menu(cx: &mut gpui::TestAppContext) {
        use ardia_state::actions::{Action, PageUpdate};

        let _scope = crate::control_scope::ControlScope::isolated();
        let world = crate::tab_lifecycle::tests::World::new(2);
        let app = &world.app;
        let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
        app.dispatch_quietly(Action::UpdatePage {
            tab: world.hidden[1].clone(),
            update: PageUpdate {
                loading: Some(true),
                ..PageUpdate::default()
            },
        });
        cx.update(|cx| shell.run_pump(cx));
        cx.update(|cx| shell.run_pump(cx));
        let before = shell.menu_rebuilds();
        let signature = shell.menu_signature;
        for tab in world.hidden {
            app.post(move |app| {
                app.dispatch_action(Action::ActivateTab { tab }).unwrap();
            });
        }
        cx.update(|cx| shell.run_pump(cx));
        assert_eq!(shell.menu_rebuilds(), before + 1);
        assert_ne!(shell.menu_signature, signature);
        let menus = cx.update(|cx| cx.get_menus().expect("installed menu bar"));
        let stop_disabled = menus.iter().flat_map(|menu| &menu.items).find_map(|item| {
            let gpui::OwnedMenuItem::Action {
                action, disabled, ..
            } = item
            else {
                return None;
            };
            let command = action.as_any().downcast_ref::<super::MenuCommand>()?;
            (command.command == "stop").then_some(*disabled)
        });
        assert_eq!(stop_disabled, Some(false));
        cx.update(|cx| shell.run_pump(cx));
        assert_eq!(shell.menu_rebuilds(), before + 1);
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn sync_menu_skips_scroll_progress_ticks_and_updates_on_real_changes(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::sync::Arc;

        use ardia_engine::{
            BrowserEngine, EngineEvent, MockBrowserEngine, PageScrollAck, ViewToken,
        };
        use ardia_state::actions::{Action, PageUpdate};
        use ardia_state::settings::SettingsPatch;

        let _scope = crate::control_scope::ControlScope::isolated();
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("menu-gate"),
        ));
        let mock = Arc::new(MockBrowserEngine::started());
        let engine: Arc<dyn BrowserEngine> = mock.clone();
        let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.start();
        let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
        cx.update(|cx| {
            let _ = shell.run_pump(cx);
        });
        let tab = app.active_tab().expect("active tab");
        let engine_tab = app.engine_tab(&tab).expect("bound tab");
        let profile = app.store().snapshot().profile_order[0].clone();
        let bar = app
            .store()
            .snapshot()
            .bookmarks_of(&profile)
            .expect("bookmark tree")
            .bar();
        for i in 0..100 {
            app.dispatch_action(Action::AddBookmark {
                profile: profile.clone(),
                parent: Some(bar.clone()),
                title: format!("Bookmark {i}"),
                url: format!("https://bm{i}.example/"),
            })
            .expect("bookmark added");
        }
        cx.update(|cx| {
            let _ = shell.run_pump(cx);
        });
        let after_setup = shell.menu_rebuilds;
        assert!(after_setup >= 1);

        let view = ViewToken::from_raw(1).expect("view token");
        for i in 0..200 {
            mock.emit(EngineEvent::PageScroll {
                view,
                ack: PageScrollAck::Update,
                consumed: true,
            });
            mock.emit(EngineEvent::StatusText {
                tab: engine_tab,
                text: format!("https://hover{i}.example/"),
            });
            mock.emit(EngineEvent::ProgressChanged {
                tab: engine_tab,
                progress: f64::from(i % 100) / 100.0,
            });
            cx.update(|cx| {
                let _ = shell.run_pump(cx);
            });
        }
        assert_eq!(
            shell.menu_rebuilds, after_setup,
            "scroll, status text, and progress ticks must not rebuild menus"
        );

        app.dispatch_action(Action::AddBookmark {
            profile: profile.clone(),
            parent: Some(bar),
            title: "Fresh Bookmark".into(),
            url: "https://fresh.example/".into(),
        })
        .expect("fresh bookmark");
        cx.update(|cx| {
            let _ = shell.run_pump(cx);
        });
        let after_bookmark = shell.menu_rebuilds;
        assert_eq!(
            after_bookmark,
            after_setup + 1,
            "adding a bookmark must rebuild menus immediately"
        );

        app.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("showBookmarks", false),
            from_sync: false,
        })
        .expect("settings update");
        cx.update(|cx| {
            let _ = shell.run_pump(cx);
        });
        let after_setting = shell.menu_rebuilds;
        assert_eq!(
            after_setting,
            after_bookmark + 1,
            "settings changes must rebuild menus immediately"
        );

        app.dispatch_quietly(Action::UpdatePage {
            tab,
            update: PageUpdate {
                loading: Some(true),
                ..PageUpdate::default()
            },
        });
        cx.update(|cx| {
            let _ = shell.run_pump(cx);
        });
        let after_loading = shell.menu_rebuilds;
        assert_eq!(
            after_loading,
            after_setting + 1,
            "loading state change must rebuild menus immediately"
        );

        app.follow_key_utility(Some(ardia_ui::UtilityWindowKind::Settings));
        cx.update(|cx| {
            shell.sync_menu(cx);
        });
        let after_settings_key = shell.menu_rebuilds;
        assert_eq!(
            after_settings_key,
            after_loading + 1,
            "settings utility focus must rebuild menus immediately"
        );
        app.follow_key_utility(None);
        cx.update(|cx| {
            shell.sync_menu(cx);
        });
        let after_unfocus_settings = shell.menu_rebuilds;
        assert_eq!(after_unfocus_settings, after_settings_key + 1);

        {
            let mut bridge = app.bridge.lock();
            bridge.extension_lists.insert(profile, Vec::new());
            bridge.extension_lists_revision = bridge.extension_lists_revision.wrapping_add(1);
        }
        cx.update(|cx| {
            shell.sync_menu(cx);
        });
        let after_ext = shell.menu_rebuilds;
        assert_eq!(
            after_ext,
            after_unfocus_settings + 1,
            "extension list changes must rebuild menus immediately"
        );

        app.effect(crate::ShellEffect::InstallMenu);
        cx.update(|cx| {
            let _ = shell.run_pump(cx);
        });
        assert_eq!(
            shell.menu_rebuilds,
            after_ext + 1,
            "InstallMenu must force a menu rebuild"
        );

        let before_stale_check = shell.menu_rebuilds;
        let stale_rev = app.menu_revision().saturating_sub(1);
        let snap = app.store().snapshot();
        let stale_key = shell.menu_sync_key(stale_rev, &snap);
        assert_eq!(
            stale_key.menu_revision, stale_rev,
            "menu_sync_key must store the pre-snapshot revision"
        );
        shell.menu_sync_key = Some(stale_key);
        cx.update(|cx| {
            shell.sync_menu(cx);
        });
        assert_eq!(
            shell.menu_rebuilds,
            before_stale_check + 1,
            "a cached key with an older revision must trigger a rebuild on the next sync"
        );

        let key_off = super::MenuSyncKey {
            menu_revision: 1,
            live_revision: 1,
            extension_lists_revision: 0,
            shift_layer_epoch: 1,
            focused_window: None,
            command_window: None,
            active_tab: None,
            settings_is_key: false,
            on_top: false,
            active_bound: false,
            peek_bound: false,
            active_reader: None,
            peek_reader: None,
            locale: ardia_ui::i18n::Locale::English,
        };
        let key_on = super::MenuSyncKey {
            on_top: true,
            ..key_off.clone()
        };
        assert_ne!(key_off, key_on);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn localize_menus_translates_marked_and_tile_pin_items_and_keeps_user_names() {
        use ardia_engine::macos::menu::{
            MenuBookmark, MenuBookmarks, MenuContext, MenuEntry, MenuItem,
        };
        use ardia_ui::i18n::{Locale, with_locale};

        fn find_command_title(
            items: &[MenuItem],
            command: &str,
            arg: Option<&str>,
        ) -> Option<String> {
            for item in items {
                match item {
                    MenuItem::Command(c) if c.command == command && c.arg.as_deref() == arg => {
                        return Some(c.title.clone());
                    }
                    MenuItem::Submenu(sub) => {
                        if let Some(found) = find_command_title(&sub.items, command, arg) {
                            return Some(found);
                        }
                    }
                    _ => {}
                }
            }
            None
        }

        fn find_submenu_title(items: &[MenuItem], wanted: &str) -> Option<String> {
            for item in items {
                if let MenuItem::Submenu(sub) = item {
                    if sub.title == wanted {
                        return Some(sub.title.clone());
                    }
                    if let Some(found) = find_submenu_title(&sub.items, wanted) {
                        return Some(found);
                    }
                }
            }
            None
        }

        with_locale(Locale::SimplifiedChinese, || {
            let context = MenuContext {
                profiles: vec![
                    MenuEntry {
                        id: "p1".into(),
                        title: "General".into(),
                        current: true,
                    },
                    MenuEntry {
                        id: "p2".into(),
                        title: "Work".into(),
                        current: false,
                    },
                ],
                bookmarks: MenuBookmarks {
                    recent: Vec::new(),
                    bar: vec![MenuBookmark {
                        id: "folder-1".into(),
                        title: "General".into(),
                        url: None,
                        children: Some(vec![MenuBookmark {
                            id: "bm-1".into(),
                            title: "General".into(),
                            url: Some("https://example.com".into()),
                            children: None,
                        }]),
                    }],
                    other: Vec::new(),
                },
                ..MenuContext::default()
            };
            let mut bar = crate::menu_bridge::native::menu_bar(&context);
            crate::menu_bridge::native::add_tile_pin_item(&mut bar, true);
            let mut marks = crate::menu_marks::MenuMarks::default();
            marks.titles.push(("togglePin".into(), "Unpin".into()));
            marks
                .titles
                .push(("bookmarkPage".into(), "Edit Bookmark\u{2026}".into()));
            crate::menu_bridge::native::apply_marks(&mut bar, &marks);
            super::localize_menus(&mut bar.menus);

            let gpui = super::gpui_menus(&bar);
            let windows_menus: Vec<&str> = gpui
                .iter()
                .filter(|menu| menu.is_windows_menu)
                .map(|menu| menu.name.as_ref())
                .collect();
            assert_eq!(windows_menus, vec!["窗口"]);

            let all: Vec<MenuItem> = bar.menus.into_iter().map(MenuItem::Submenu).collect();
            assert_eq!(
                find_command_title(&all, "togglePin", None).as_deref(),
                Some("取消置顶")
            );
            assert_eq!(
                find_command_title(&all, "togglePin", Some("tile")).as_deref(),
                Some("将置顶标签页移至顶部应用")
            );
            assert_eq!(
                find_command_title(&all, "bookmarkPage", None).as_deref(),
                Some("编辑书签\u{2026}")
            );
            assert_eq!(
                find_command_title(&all, "switchProfile", Some("p1")).as_deref(),
                Some("General")
            );
            assert_eq!(
                find_command_title(&all, "moveTabToProfile", Some("p1")).as_deref(),
                Some("General")
            );
            assert_eq!(
                find_command_title(&all, "openBookmark", Some("bm-1")).as_deref(),
                Some("General")
            );
            assert_eq!(
                find_command_title(&all, "addFolderToSidebar", Some("folder-1")).as_deref(),
                Some("作为分组添加到侧边栏")
            );
            assert_eq!(
                find_submenu_title(&all, "General").as_deref(),
                Some("General")
            );
            assert_eq!(
                find_submenu_title(&all, "书签栏").as_deref(),
                Some("书签栏")
            );
            assert_eq!(
                find_command_title(&all, "moveTabToWindow", Some("new")).as_deref(),
                Some("新建窗口")
            );
        });
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn sync_menu_defers_while_native_menu_tracks_and_flushes_after_end(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::sync::Arc;

        use ardia_engine::{
            BrowserEngine, EngineEvent, MockBrowserEngine, PageScrollAck, ViewToken,
        };
        use ardia_state::actions::Action;
        use ardia_state::settings::SettingsPatch;

        fn menus_contain_title(menus: &[gpui::OwnedMenu], needle: &str) -> bool {
            fn item_contains(item: &gpui::OwnedMenuItem, needle: &str) -> bool {
                match item {
                    gpui::OwnedMenuItem::Action { name, .. } => name.as_str() == needle,
                    gpui::OwnedMenuItem::Submenu(sub) => {
                        sub.name.as_str() == needle
                            || sub.items.iter().any(|child| item_contains(child, needle))
                    }
                    gpui::OwnedMenuItem::Separator | gpui::OwnedMenuItem::SystemMenu(_) => false,
                }
            }
            menus.iter().any(|menu| {
                menu.name.as_str() == needle
                    || menu.items.iter().any(|item| item_contains(item, needle))
            })
        }

        let _scope = crate::control_scope::ControlScope::isolated();
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("menu-tracking-defer"),
        ));
        let mock = Arc::new(MockBrowserEngine::started());
        let engine: Arc<dyn BrowserEngine> = mock.clone();
        let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        let (sender, mut wakes) = futures::channel::mpsc::unbounded::<()>();
        let test_thread = std::thread::current().id();
        app.set_waker(move || {
            if std::thread::current().id() == test_thread {
                let _ = sender.unbounded_send(());
            }
        });
        let mut take_wakes = move || {
            let mut taken = 0;
            while wakes.try_recv().is_ok() {
                taken += 1;
            }
            taken
        };
        crate::menu_tracking::install(&app);
        app.start();
        let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
        fn pump_until_idle(cx: &mut gpui::TestAppContext, shell: &mut super::Shell) {
            for _ in 0..32 {
                cx.run_until_parked();
                let opened = cx.update(|cx| shell.run_pump(cx));
                cx.run_until_parked();
                let reopened = cx.update(|cx| shell.run_pump(cx));
                cx.run_until_parked();
                if !opened && !reopened {
                    return;
                }
            }
            panic!("the shell pump never went idle");
        }
        pump_until_idle(cx, &mut shell);
        app.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("showBookmarks", true),
            from_sync: false,
        })
        .expect("settings updated");
        pump_until_idle(cx, &mut shell);
        take_wakes();
        let initial_rebuilds = shell.menu_rebuilds();
        assert!(initial_rebuilds >= 1);
        assert!(!shell.menu_sync_deferred());

        let tab = app.active_tab().expect("active tab");
        let engine_tab = app.engine_tab(&tab).expect("bound tab");
        let profile = app.store().snapshot().profile_order[0].clone();
        let bar = app
            .store()
            .snapshot()
            .bookmarks_of(&profile)
            .expect("bookmark tree")
            .bar();
        let menu_bar_root = 0x1000;
        let popup_root = 0x2000;

        crate::menu_tracking::note_begin(menu_bar_root);
        let view = ViewToken::from_raw(1).expect("view token");
        mock.emit(EngineEvent::PageScroll {
            view,
            ack: PageScrollAck::Update,
            consumed: true,
        });
        mock.emit(EngineEvent::ProgressChanged {
            tab: engine_tab,
            progress: 0.5,
        });
        pump_until_idle(cx, &mut shell);
        take_wakes();
        assert_eq!(shell.menu_rebuilds(), initial_rebuilds);
        assert!(
            !shell.menu_sync_deferred(),
            "unchanged menu state during tracking must not mark a deferred sync"
        );

        app.dispatch_action(Action::AddBookmark {
            profile,
            parent: Some(bar),
            title: "Deferred Menu Bookmark".into(),
            url: "https://deferred.example/".into(),
        })
        .expect("bookmark added");
        assert!(take_wakes() >= 1, "a bookmark change must wake the shell");
        pump_until_idle(cx, &mut shell);
        take_wakes();
        cx.update(|cx| {
            let installed = cx.get_menus().unwrap_or_default();
            assert!(
                !menus_contain_title(&installed, "Deferred Menu Bookmark"),
                "open native menu must not be replaced while tracking"
            );
        });
        assert_eq!(
            shell.menu_rebuilds(),
            initial_rebuilds,
            "sync_menu must not rebuild or install while a native menu is tracking"
        );
        assert!(shell.menu_sync_deferred());

        crate::menu_tracking::note_begin(popup_root);
        assert!(!crate::menu_tracking::note_end(popup_root));
        assert_eq!(
            take_wakes(),
            0,
            "closing an inner menu while the menu bar stays open must not wake a flush"
        );
        assert!(crate::menu_tracking::is_tracking());

        assert!(crate::menu_tracking::note_end(menu_bar_root));
        assert!(
            take_wakes() >= 1,
            "ending outermost menu tracking must wake the shell to flush deferred sync"
        );
        pump_until_idle(cx, &mut shell);
        take_wakes();
        cx.update(|cx| {
            let installed = cx.get_menus().unwrap_or_default();
            assert!(
                menus_contain_title(&installed, "Deferred Menu Bookmark"),
                "the wake from the menu close must install the deferred change"
            );
        });
        assert_eq!(shell.menu_rebuilds(), initial_rebuilds + 1);
        assert!(!shell.menu_sync_deferred());

        pump_until_idle(cx, &mut shell);
        take_wakes();
        assert_eq!(
            shell.menu_rebuilds(),
            initial_rebuilds + 1,
            "flushed sync must not trigger another rebuild on the next pump"
        );

        let before_layout = ardia_state::shortcuts::ShiftLayer::from_keys([('1', '!')]);
        let after_layout = ardia_state::shortcuts::ShiftLayer::from_keys([('1', '"')]);
        crate::global_hotkey::hold_shift_layer(before_layout.clone());
        cx.update(|cx| {
            ardia_ui::keybindings::set_shift_layer(before_layout, cx);
            cx.set_menus(Vec::new());
        });
        crate::menu_tracking::note_begin(menu_bar_root);
        crate::global_hotkey::input_source_changed(&app);
        assert!(
            take_wakes() >= 1,
            "an input source change must wake the shell"
        );
        crate::global_hotkey::hold_shift_layer(after_layout);
        pump_until_idle(cx, &mut shell);
        take_wakes();
        cx.update(|cx| {
            assert_eq!(
                ardia_ui::keybindings::shift_layer(cx).typed_with_shift('1'),
                Some('"'),
                "GPUI key handling must take the new layout while a native menu tracks"
            );
            assert!(
                cx.get_menus().unwrap_or_default().is_empty(),
                "an input source change must not reinstall the open menu bar"
            );
        });
        assert!(crate::menu_tracking::is_tracking());
        assert!(shell.menu_sync_deferred());

        assert!(crate::menu_tracking::note_end(menu_bar_root));
        assert!(take_wakes() >= 1);
        pump_until_idle(cx, &mut shell);
        take_wakes();
        cx.update(|cx| {
            assert!(
                menus_contain_title(
                    &cx.get_menus().unwrap_or_default(),
                    "Deferred Menu Bookmark"
                ),
                "a layout-only change must reinstall the menu bar once tracking ends"
            );
        });
        assert!(!shell.menu_sync_deferred());
    }

    #[test]
    fn launch_image_client_waits_for_a_valid_request_and_shares_initialization() {
        use futures::FutureExt as _;
        use http_client::{AsyncBody, HttpClient as _};
        use std::sync::Arc;

        let (started, mut starting) = futures::channel::oneshot::channel();
        let (ready, wait) = futures::channel::oneshot::channel();
        let client = super::BoundedImageHttpClient::new(async move {
            started.send(()).unwrap();
            wait.await.unwrap();
            Arc::new(http_client::BlockedHttpClient) as super::ImageClient
        });
        let request = || client.get("https://example.com/image", AsyncBody::empty(), false);
        assert!(client.user_agent().is_none());
        assert!(client.proxy().is_none());
        let invalid = client.get("file:///image", AsyncBody::empty(), false);
        assert!(invalid.now_or_never().unwrap().is_err());
        assert_eq!(starting.try_recv().unwrap(), None);

        let mut first = request();
        let mut second = request();
        assert!(first.as_mut().now_or_never().is_none());
        assert_eq!(starting.try_recv().unwrap(), Some(()));
        assert!(second.as_mut().now_or_never().is_none());
        drop(first);
        ready.send(()).unwrap();
        for response in [second, request()] {
            let error = futures::executor::block_on(response).err().unwrap();
            assert_eq!(
                error.downcast_ref::<std::io::Error>().unwrap().kind(),
                std::io::ErrorKind::PermissionDenied
            );
        }
        assert!(client.inner.peek().is_some());
    }

    #[test]
    fn bounded_image_http_client_enforces_size_concurrency_and_dimension_limits() {
        use super::{BoundedImageHttpClient, check_decoded_image_dimensions};
        use futures::FutureExt as _;
        use http_client::{AsyncBody, HttpClient, Request, Response};
        use std::sync::Arc;

        struct StubClient {
            body: Vec<u8>,
            content_length: Option<u64>,
        }

        impl HttpClient for StubClient {
            fn send(
                &self,
                _req: Request<AsyncBody>,
            ) -> futures::future::BoxFuture<'static, anyhow::Result<Response<AsyncBody>>>
            {
                let body = self.body.clone();
                let content_length = self.content_length;
                async move {
                    let mut builder = Response::builder().status(200);
                    if let Some(len) = content_length {
                        builder = builder.header("content-length", len.to_string());
                    }
                    Ok(builder.body(AsyncBody::from(body))?)
                }
                .boxed()
            }

            fn user_agent(&self) -> Option<&http_client::http::HeaderValue> {
                None
            }

            fn proxy(&self) -> Option<&http_client::Url> {
                None
            }
        }

        let oversized = BoundedImageHttpClient::with_limits(
            Arc::new(StubClient {
                body: vec![0u8; 64],
                content_length: None,
            }),
            4,
            32,
        );
        let req = Request::get("https://example.com/huge.bin")
            .body(AsyncBody::empty())
            .unwrap();
        assert!(futures::executor::block_on(oversized.send(req)).is_err());

        let header_oversized = BoundedImageHttpClient::with_limits(
            Arc::new(StubClient {
                body: vec![0u8; 8],
                content_length: Some(100),
            }),
            4,
            32,
        );
        let req = Request::get("https://example.com/header.bin")
            .body(AsyncBody::empty())
            .unwrap();
        assert!(futures::executor::block_on(header_oversized.send(req)).is_err());

        let mut tiny_png = Vec::new();
        image::RgbaImage::new(16, 16)
            .write_to(
                &mut std::io::Cursor::new(&mut tiny_png),
                image::ImageFormat::Png,
            )
            .unwrap();
        assert!(check_decoded_image_dimensions(&tiny_png).is_ok());

        let mut bomb_png = tiny_png.clone();
        bomb_png[16..20].copy_from_slice(&20_000u32.to_be_bytes());
        bomb_png[20..24].copy_from_slice(&20_000u32.to_be_bytes());
        let mut crc = 0xffff_ffffu32;
        for &byte in &bomb_png[12..29] {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        bomb_png[29..33].copy_from_slice(&(!crc).to_be_bytes());
        let bomb_err = check_decoded_image_dimensions(&bomb_png).unwrap_err();
        assert!(
            bomb_err.to_string().contains("exceed limit"),
            "unexpected error: {bomb_err}"
        );

        struct GatedStub {
            gate: parking_lot::Mutex<Option<futures::channel::oneshot::Receiver<()>>>,
            body: Vec<u8>,
        }

        impl HttpClient for GatedStub {
            fn send(
                &self,
                req: Request<AsyncBody>,
            ) -> futures::future::BoxFuture<'static, anyhow::Result<Response<AsyncBody>>>
            {
                let rx = if req.uri().path() == "/first" {
                    self.gate.lock().take()
                } else {
                    None
                };
                let body = self.body.clone();
                async move {
                    if let Some(rx) = rx {
                        let _ = rx.await;
                    }
                    Ok(Response::builder()
                        .status(200)
                        .body(AsyncBody::from(body))?)
                }
                .boxed()
            }

            fn user_agent(&self) -> Option<&http_client::http::HeaderValue> {
                None
            }

            fn proxy(&self) -> Option<&http_client::Url> {
                None
            }
        }

        let (release_tx, release_rx) = futures::channel::oneshot::channel();
        let queued = BoundedImageHttpClient::with_limits(
            Arc::new(GatedStub {
                gate: parking_lot::Mutex::new(Some(release_rx)),
                body: tiny_png.clone(),
            }),
            1,
            1024,
        );
        let first_req = Request::get("https://example.com/first")
            .body(AsyncBody::empty())
            .unwrap();
        let second_req = Request::get("https://example.com/second")
            .body(AsyncBody::empty())
            .unwrap();
        let first_fut = queued.send(first_req);
        let second_fut = queued.send(second_req);
        let (first_res, second_res) = futures::executor::block_on(async move {
            let releaser = async move {
                let _ = release_tx.send(());
            };
            let (a, b, _) = futures::future::join3(first_fut, second_fut, releaser).await;
            (a, b)
        });
        assert_eq!(first_res.unwrap().status(), 200);
        assert_eq!(second_res.unwrap().status(), 200);

        struct StallingStub {
            stall: std::sync::atomic::AtomicBool,
            body: Vec<u8>,
        }

        impl HttpClient for StallingStub {
            fn send(
                &self,
                _req: Request<AsyncBody>,
            ) -> futures::future::BoxFuture<'static, anyhow::Result<Response<AsyncBody>>>
            {
                let stall = self.stall.swap(false, std::sync::atomic::Ordering::AcqRel);
                let body = self.body.clone();
                async move {
                    if stall {
                        futures::future::pending::<()>().await;
                    }
                    Ok(Response::builder()
                        .status(200)
                        .body(AsyncBody::from(body))?)
                }
                .boxed()
            }

            fn user_agent(&self) -> Option<&http_client::http::HeaderValue> {
                None
            }

            fn proxy(&self) -> Option<&http_client::Url> {
                None
            }
        }

        let stalling = BoundedImageHttpClient::with_limits_and_timeout(
            Arc::new(StallingStub {
                stall: std::sync::atomic::AtomicBool::new(true),
                body: tiny_png.clone(),
            }),
            1,
            1024,
            std::time::Duration::from_millis(50),
        );
        let stalled_req = Request::get("https://example.com/stall.png")
            .body(AsyncBody::empty())
            .unwrap();
        let timeout_err = futures::executor::block_on(stalling.send(stalled_req))
            .err()
            .expect("stalled fetch must time out");
        assert!(
            timeout_err.to_string().contains("timed out"),
            "{timeout_err}"
        );
        let recovered_req = Request::get("https://example.com/ok.png")
            .body(AsyncBody::empty())
            .unwrap();
        assert_eq!(
            futures::executor::block_on(stalling.send(recovered_req))
                .unwrap()
                .status(),
            200
        );

        struct RedirectStub {
            location: String,
            body: Vec<u8>,
        }

        impl HttpClient for RedirectStub {
            fn send(
                &self,
                req: Request<AsyncBody>,
            ) -> futures::future::BoxFuture<'static, anyhow::Result<Response<AsyncBody>>>
            {
                let uri = req.uri().to_string();
                let location = self.location.clone();
                let body = self.body.clone();
                async move {
                    if uri.ends_with("/start") {
                        Ok(Response::builder()
                            .status(302)
                            .header("location", location)
                            .body(AsyncBody::empty())?)
                    } else {
                        Ok(Response::builder()
                            .status(200)
                            .body(AsyncBody::from(body))?)
                    }
                }
                .boxed()
            }

            fn user_agent(&self) -> Option<&http_client::http::HeaderValue> {
                None
            }

            fn proxy(&self) -> Option<&http_client::Url> {
                None
            }
        }

        use http_client::{HttpRequestExt as _, RedirectPolicy};
        let cross_host = BoundedImageHttpClient::with_limits(
            Arc::new(RedirectStub {
                location: "https://evil.example/pixel.png".into(),
                body: tiny_png.clone(),
            }),
            4,
            1024,
        );
        let req = Request::builder()
            .uri("https://cdn.example/start")
            .follow_redirects(RedirectPolicy::FollowAll)
            .body(AsyncBody::empty())
            .unwrap();
        let err = futures::executor::block_on(cross_host.send(req))
            .err()
            .expect("cross-host redirect must fail");
        assert!(err.to_string().contains("cross-host"), "{err}");

        let same_host = BoundedImageHttpClient::with_limits(
            Arc::new(RedirectStub {
                location: "/final.png".into(),
                body: tiny_png,
            }),
            4,
            1024,
        );
        let req = Request::builder()
            .uri("https://cdn.example/start")
            .follow_redirects(RedirectPolicy::FollowAll)
            .body(AsyncBody::empty())
            .unwrap();
        let ok = futures::executor::block_on(same_host.send(req)).unwrap();
        assert_eq!(ok.status(), 200);
    }
}
