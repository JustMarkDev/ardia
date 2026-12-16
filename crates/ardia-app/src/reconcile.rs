mod placement;
mod reload;
mod service_profile;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_engine::{
    Adoption, BrowserEngine, EngineBackend, EngineError, EngineEvent, EngineProfileId, EngineTabId,
    EngineWindowId, OpenTab, Rect, Reply, Rgba, TabCommand,
};
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::model::{PageEngine, PageKind};
use ardia_state::windows::{BrowserWindow, WindowKind};
use ardia_state::{BrowserState, ProfileId, TabId, WindowId};
use ardia_ui::UtilityWindowKind;
use serde_json::{Value, json};

use crate::coordinator::{AppCoordinator, Applied, HostedWindow, ShellEffect};
use placement::{Placement, Refusal, Refused, Slot};

const PROFILE_ATTEMPTS: u32 = 3;
const WINDOW_ATTEMPTS: u32 = 2;
const BLOCKED_RESTORE_CHROME_HOSTS: &[&str] = &[
    "badcastcrash",
    "checkcrash",
    "crash",
    "crashdump",
    "gpuclean",
    "gpucrash",
    "gpuhang",
    "hang",
    "inducebrowsercrashforrealz",
    "inducebrowserdcheckforrealz",
    "kill",
    "memory-exhaust",
    "memory-pressure-critical",
    "memory-pressure-moderate",
    "quit",
    "restart",
    "shorthang",
    "webuijserror",
];

fn engine_restore_url(url: &str) -> String {
    let target = ardia_state::omnibox::url::to_engine_url(url);
    let lower = target.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("chrome://") {
        let host = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
        if BLOCKED_RESTORE_CHROME_HOSTS.contains(&host) {
            return String::new();
        }
    }
    target
}

#[cfg(test)]
thread_local! {
    static MANUAL_TAB_SWITCHES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn ticket_for<'a>(
    bridge: &'a mut crate::coordinator::Bridge,
    window_id: &WindowId,
    tab_id: &TabId,
) -> &'a mut crate::coordinator::TabSwitchTicket {
    match bridge.tab_switches.entry(window_id.clone()) {
        std::collections::hash_map::Entry::Occupied(open) if open.get().tab == *tab_id => {
            open.into_mut()
        }
        entry => {
            bridge.tab_switch_generation += 1;
            entry
                .insert_entry(crate::coordinator::TabSwitchTicket {
                    tab: tab_id.clone(),
                    generation: bridge.tab_switch_generation,
                    released: false,
                    activation_retried: false,
                })
                .into_mut()
        }
    }
}

fn ticket_open(
    bridge: &crate::coordinator::Bridge,
    window_id: &WindowId,
    tab_id: &TabId,
    generation: u64,
) -> bool {
    bridge
        .tab_switches
        .get(window_id)
        .is_some_and(|open| open.tab == *tab_id && open.generation == generation)
}

fn spend_tab_switch(
    bridge: &mut crate::coordinator::Bridge,
    window_id: &WindowId,
    shown: Option<&TabId>,
    latest: Option<&TabId>,
) {
    if bridge
        .tab_switches
        .get(window_id)
        .is_some_and(|open| Some(&open.tab) == shown || Some(&open.tab) != latest)
    {
        bridge.tab_switches.remove(window_id);
    }
}

const BUSY_ADOPTION_RETRY: Duration = Duration::from_millis(32);

fn is_still_opening(problem: &EngineError) -> bool {
    matches!(problem, EngineError::Failed(message) if message.contains("still opening"))
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SlotTarget {
    pub(crate) frame: Rect,
    pub(crate) holes: Vec<ardia_engine::PageHole>,
    pub(crate) radius: f64,
    pub(crate) top_radius: f64,
}

impl From<Rect> for SlotTarget {
    fn from(frame: Rect) -> Self {
        Self {
            frame,
            holes: Vec::new(),
            radius: 0.0,
            top_radius: 0.0,
        }
    }
}

fn is_waiting_for_attach(problem: &EngineError) -> bool {
    matches!(problem, EngineError::Failed(message) if message.contains("waiting for the app to attach"))
}

impl Refused for EngineError {
    fn refusal(&self) -> Refusal {
        if self.is_gone() || is_still_opening(self) {
            Refusal::NothingToPlace
        } else if is_waiting_for_attach(self) {
            Refusal::WaitingForAttach
        } else {
            Refusal::Failed
        }
    }
}

impl Slot for SlotTarget {
    type Error = EngineError;
}

pub(crate) type SlotPlacement = Placement<SlotTarget>;

pub(crate) enum ExpectedProfile {
    Regular(String),
    Private {
        original: ProfileId,
        original_engine: EngineProfileId,
        expected_folder: String,
    },
}

pub(crate) fn contents_background(
    state: &BrowserState,
    window: &WindowId,
    system_dark: bool,
) -> Rgba {
    let color = state
        .theme(window.as_str(), system_dark, false)
        .treatment()
        .page_background();
    Rgba {
        r: f64::from(color.r),
        g: f64::from(color.g),
        b: f64::from(color.b),
        a: 1.0,
    }
}

fn apply_contents_background(engine: &dyn BrowserEngine, tab: EngineTabId, color: Rgba) -> bool {
    engine
        .tab_command(
            tab,
            TabCommand::SetContentsBackgroundColor { color: Some(color) },
        )
        .is_ok()
}

fn frame_rect(window: &BrowserWindow, fallback: Rect) -> Rect {
    window
        .frame
        .filter(|frame| frame.is_valid())
        .map_or(fallback, |frame| {
            Rect::new(frame.x, frame.y, frame.width, frame.height)
        })
}

fn little_ardia_frame(saved: [f64; 2]) -> Rect {
    let [width, height] = saved;
    let fallback = ardia_theme::layout::LITTLE_ARDIA_DEFAULT_SIZE;
    let side = |value: f64, default: f32| {
        if value.is_finite() && value > 0.0 {
            value
        } else {
            f64::from(default)
        }
    };
    Rect::new(
        0.0,
        0.0,
        side(width, fallback[0]),
        side(height, fallback[1]),
    )
}

fn utility_kind(kind: WindowKind) -> Option<UtilityWindowKind> {
    match kind {
        WindowKind::Settings => Some(UtilityWindowKind::Settings),
        WindowKind::Import => Some(UtilityWindowKind::Import),
        WindowKind::Onboarding => Some(UtilityWindowKind::Onboarding),
        _ => None,
    }
}

const PRIMARY_TABS_HOLD: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowTabs {
    Started,
    Waiting,
    Unreachable,
}

pub(crate) fn primary_browser_window(state: &BrowserState) -> Option<WindowId> {
    state
        .focus_order
        .iter()
        .chain(state.window_order.iter())
        .find(|id| state.window(id.as_str()).is_some_and(|w| w.kind.has_tabs()))
        .cloned()
}

pub use ardia_state::tab_use::shown_in as shown_tabs;

pub fn hidden_pages(state: &BrowserState, window: &BrowserWindow, shown: &[TabId]) -> Vec<TabId> {
    window
        .tab_ids
        .iter()
        .filter(|tab| !shown.contains(tab))
        .filter(|tab| {
            state.tab(tab.as_str()).is_some_and(|t| {
                t.window_id == window.id && crate::tab_lifecycle::keeps_hidden_page(t)
            })
        })
        .cloned()
        .collect()
}

impl AppCoordinator {
    pub(crate) fn reconcile(&self) {
        self.reconcile_in(false);
    }

    pub(crate) fn reconcile_showing_windows_first(&self) {
        self.reconcile_in(true);
    }

    fn reconcile_in(&self, show_windows_first: bool) {
        let Some(engine) = self.engine() else {
            return;
        };
        if !engine.is_started() || self.is_shutting_down() {
            return;
        }
        self.reconcile_runs
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.take_dirty();
        self.show_held_windows_if_asked();
        let state = self.shown_state();
        self.apply_page_scroll_bars(state.settings.page_scroll_bars);
        self.apply_link_keys(&state, &engine);
        self.apply_selection_search(&state, engine.as_ref());
        let requested = self.bridge.lock().gpui_requested.len();
        let primary_tabs_shown = self
            .first_window_tabs_shown
            .load(std::sync::atomic::Ordering::Acquire);
        let holding_for_primary = !primary_tabs_shown
            && self
                .shows_windows_before_tabs
                .load(std::sync::atomic::Ordering::Acquire);
        let shows_before_tabs = show_windows_first && holding_for_primary;
        let primary = primary_browser_window(&state);
        let only_window = primary.as_ref().filter(|_| holding_for_primary);
        self.open_new_windows(&state, &engine, only_window);
        self.hold_wanted_pages();
        if shows_before_tabs && self.bridge.lock().gpui_requested.len() > requested {
            *self.launch_spare_after_present.lock() = primary.clone();
            self.windows_waiting_to_show
                .store(true, std::sync::atomic::Ordering::Release);
            self.mark_dirty();
            return;
        }
        let presented = self.launch_spare_after_present.lock().take();
        if let Some(window) = presented {
            self.warm_spare_renderer_for_launch(&state, Some(&window), &engine);
        }
        self.take_in_strays(&state, &engine);
        self.refresh_profile_bindings(&state);
        self.show_extension_install_notices(&state);
        self.adopt_moved_tabs(&state, &engine);
        self.announce_vanished_extension_windows(&state, &engine);
        self.close_vanished_tabs(&state, &engine);
        self.close_vanished_windows(&state, &engine);
        self.settle_popup_shares_of_closed_tabs(&state);
        if crate::webkit::page::set_fraud_warnings(state.settings.webkit_fraud_warnings) {
            log::info!(
                "WebKit fraud warnings are {}",
                if state.settings.webkit_fraud_warnings {
                    "on"
                } else {
                    "off"
                }
            );
        }
        let state = self.shown_state();
        self.apply_default_page_zoom(state.settings.page_zoom());
        self.reconcile_webkit(&state);
        let state = self.shown_state();
        let mut primary_tabs = None;
        self.bridge.lock().lifecycle.begin_pass();
        for window in state
            .window_order
            .iter()
            .filter_map(|id| state.window(id.as_str()))
        {
            if window.kind.has_tabs() {
                let shown = self.show_window_tabs(&state, window, &engine);
                if primary.as_ref() == Some(&window.id) {
                    primary_tabs = Some(shown);
                }
            }
        }
        self.bridge.lock().lifecycle.end_pass();
        self.note_shown_tabs(&state, ardia_state::store::now_ms());
        self.release_closed_hidden_pages();
        if !primary_tabs_shown && self.primary_tabs_released(primary.is_some(), primary_tabs) {
            self.first_window_tabs_shown
                .store(true, std::sync::atomic::Ordering::Release);
            let state = self.shown_state();
            let before = self.bridge.lock().gpui_requested.len();
            self.open_new_windows(&state, &engine, None);
            if self.bridge.lock().gpui_requested.len() > before {
                if shows_before_tabs {
                    self.windows_waiting_to_show
                        .store(true, std::sync::atomic::Ordering::Release);
                }
                self.mark_dirty();
            }
        }
        let state = self.shown_state();
        self.apply_tab_settings(&state, &engine);
        self.apply_pages_peeking_other_sites(&state, &engine);
        self.place_adopted_extension_tabs();
        let state = self.shown_state();
        self.sync_extension_windows(&state, &engine);
        self.apply_auto_pip_for(&state, &engine);
        self.apply_video_upscaling(state.settings.video_upscaling, &engine);
        self.apply_adaptive_dark(&state, &engine);
        self.apply_pip_close_pauses_video(state.settings.pip_close_pauses_video, &engine);
        self.apply_pip_glass(state.settings.liquid_glass_enabled(), &engine);
        self.apply_pip_captions(&state.settings, engine.as_ref());
        self.sync_global_hotkey();
        self.apply_command_scroll_zoom(state.settings.command_scroll_zoom);
        self.apply_mouse_gestures(state.settings.mouse_gestures);
        self.apply_middle_click_autoscroll(state.settings.middle_click_autoscroll);
    }

    fn primary_tabs_released(&self, has_primary: bool, primary_tabs: Option<WindowTabs>) -> bool {
        match primary_tabs {
            Some(WindowTabs::Started | WindowTabs::Unreachable) => true,
            None if !has_primary => true,
            _ => self.primary_hold_ran_out(),
        }
    }

    fn primary_hold_ran_out(&self) -> bool {
        let (since, first) = {
            let mut held = self.first_window_hold_since.lock();
            let first = held.is_none();
            (*held.get_or_insert_with(std::time::Instant::now), first)
        };
        if first {
            self.later_under(
                "first-window-hold",
                crate::counted::token(),
                PRIMARY_TABS_HOLD,
                |coordinator| coordinator.mark_dirty(),
            );
        }
        let ran_out = since.elapsed() >= PRIMARY_TABS_HOLD;
        if ran_out {
            log::warn!(
                "the first window's tabs didn't start within {} ms; opening the other windows",
                PRIMARY_TABS_HOLD.as_millis()
            );
        }
        ran_out
    }

    fn profile_unreachable(&self, state: &BrowserState, profile: &ProfileId) -> bool {
        let original = if profile.is_incognito() {
            profile.incognito_original()
        } else {
            profile.clone()
        };
        if !state.profiles.contains_key(&original) {
            return true;
        }
        let bridge = self.bridge.lock();
        [profile, &original]
            .into_iter()
            .any(|id| bridge.profile_failures.get(id).copied().unwrap_or(0) >= PROFILE_ATTEMPTS)
    }

    fn open_new_windows(
        &self,
        state: &BrowserState,
        engine: &Arc<dyn BrowserEngine>,
        only_window: Option<&WindowId>,
    ) {
        for window in state
            .window_order
            .iter()
            .filter_map(|id| state.window(id.as_str()))
        {
            if let Some(only) = only_window
                && &window.id != only
            {
                continue;
            }
            if let Some(kind) = utility_kind(window.kind) {
                let fresh = self.bridge.lock().gpui_requested.insert(window.id.clone());
                if fresh {
                    self.effect(ShellEffect::OpenUtility(kind));
                }
                continue;
            }
            if !window.kind.has_tabs() || self.engine_window(&window.id).is_some() {
                continue;
            }
            let failures = self
                .bridge
                .lock()
                .window_failures
                .get(&window.id)
                .copied()
                .unwrap_or(0);
            if failures >= WINDOW_ATTEMPTS {
                continue;
            }
            if engine.app_owns_windows() {
                let retry = {
                    let bridge = self.bridge.lock();
                    bridge
                        .unattached
                        .get(&window.id)
                        .copied()
                        .filter(|_| bridge.gpui.contains_key(&window.id))
                };
                match retry {
                    Some((native, content)) => self.attach_app_window(
                        &window.id,
                        ardia_engine::NativeWindowHandle(native as usize as *mut std::ffi::c_void),
                        content,
                    ),
                    None => self.request_gpui_window(&window.id, window.kind, None),
                }
                continue;
            }
            let fallback = if window.kind == WindowKind::LittleArdia {
                little_ardia_frame(state.settings.little_ardia_size)
            } else {
                self.config.default_frame
            };
            match engine.create_window(frame_rect(window, fallback)) {
                Ok(engine_window) => {
                    self.bridge
                        .lock()
                        .windows
                        .insert(window.id.clone(), engine_window);
                    let native = self.hosted_native_window(engine_window);
                    let fit = native.as_ref().and_then(|native| {
                        crate::window_frames::place(
                            native.handle(),
                            &crate::window_frames::Placement {
                                kind: window.kind,
                                frame: window.frame,
                                display: window.display.as_deref(),
                                little_size: state.settings.little_ardia_size,
                                pointer: window.chrome.link_pointer,
                            },
                        )
                    });
                    self.open_gpui_window(&window.id, window.kind, engine_window);
                    if let Some(native) = native {
                        crate::window_frames::watch(
                            native.handle(),
                            window.id.clone(),
                            window.kind,
                            fit,
                            self.frame_sink(),
                        );
                    }
                }
                Err(problem) => {
                    log::warn!("{} has no engine window: {problem}", window.id);
                    *self
                        .bridge
                        .lock()
                        .window_failures
                        .entry(window.id.clone())
                        .or_default() += 1;
                    if failures + 1 >= WINDOW_ATTEMPTS {
                        self.request_gpui_window(&window.id, window.kind, None);
                    } else {
                        self.mark_dirty();
                    }
                }
            }
        }
    }

    pub(crate) fn open_gpui_window(
        &self,
        window: &WindowId,
        kind: WindowKind,
        engine_window: EngineWindowId,
    ) {
        let host = if self.config.hosts_native_windows {
            self.retain_host(engine_window)
        } else {
            None
        };
        if kind == WindowKind::LittleArdia
            && let Some(native) = self.hosted_native_window(engine_window)
        {
            self.prepare_little_window(window, &native);
        }
        self.request_gpui_window(window, kind, host);
    }

    pub fn attach_app_window(
        &self,
        window: &WindowId,
        native: ardia_engine::NativeWindowHandle,
        content: Rect,
    ) {
        let Some(engine) = self.engine().filter(|engine| engine.app_owns_windows()) else {
            return;
        };
        if self.engine_window(window).is_some() {
            return;
        }
        match engine.attach_app_window(native, Some(content)) {
            Ok(engine_window) => {
                let mut bridge = self.bridge.lock();
                bridge.unattached.remove(window);
                bridge.windows.insert(window.clone(), engine_window);
                drop(bridge);
                self.register_app_window(
                    window,
                    ardia_platform::HostWindowHandle::from_ptr(native.as_ptr()),
                );
                self.hold_wanted_pages();
                self.mark_dirty();
            }
            Err(problem) => {
                log::warn!("{window} couldn't take page content: {problem}");
                let mut bridge = self.bridge.lock();
                *bridge.window_failures.entry(window.clone()).or_default() += 1;
                bridge
                    .unattached
                    .insert(window.clone(), (native.as_ptr() as usize as u64, content));
                drop(bridge);
                self.mark_dirty();
            }
        }
    }

    pub fn detach_app_windows(&self) {
        let Some(engine) = self.engine().filter(|engine| engine.app_owns_windows()) else {
            return;
        };
        let windows: Vec<EngineWindowId> = {
            let mut bridge = self.bridge.lock();
            bridge.app_windows.clear();
            bridge.windows.iter().map(|(_, window)| *window).collect()
        };
        for window in windows {
            engine.detach_app_window(window);
        }
    }

    pub(crate) fn frame_sink(&self) -> crate::window_frames::FrameSink {
        let coordinator = self.weak();
        std::rc::Rc::new(move |window, frame, fitted| {
            if let Some(coordinator) = coordinator.upgrade() {
                coordinator.dispatch_quietly(Action::SetWindowFrame {
                    window,
                    frame: Some(frame),
                    maximized: false,
                    fitted,
                });
            }
        })
    }

    pub(crate) fn hosted_native_window(
        &self,
        engine_window: EngineWindowId,
    ) -> Option<ardia_engine::NativeWindow> {
        if !self.config.hosts_native_windows {
            return None;
        }
        self.engine()?.native_window_handle(engine_window).ok()
    }

    pub(crate) fn request_gpui_window(
        &self,
        window: &WindowId,
        kind: WindowKind,
        host: Option<HostedWindow>,
    ) {
        if self.holds_chrome_for_page(window, kind, host) {
            return;
        }
        let fresh = {
            let mut bridge = self.bridge.lock();
            !bridge.gpui.contains_key(window) && bridge.gpui_requested.insert(window.clone())
        };
        if fresh {
            self.effect(ShellEffect::OpenBrowserWindow {
                window: window.clone(),
                kind,
                host,
            });
        }
    }

    fn retain_host(&self, engine_window: EngineWindowId) -> Option<HostedWindow> {
        let engine = self.engine()?;
        let _ = self.side()?;
        let native = engine.native_window_handle(engine_window).ok()?;
        let view = engine.window_host_view(engine_window).ok()?;
        let host = HostedWindow {
            window: native.handle().as_ptr() as usize,
            view: view.handle().as_ptr() as usize,
        };
        if host.window == 0 || host.view == 0 {
            return None;
        }
        self.host_engine_window(engine_window, native, view);
        Some(host)
    }

    fn take_in_strays(&self, state: &BrowserState, engine: &Arc<dyn BrowserEngine>) {
        let strays: Vec<(WindowId, EngineTabId)> = self
            .bridge
            .lock()
            .strays
            .iter()
            .map(|(window, tab)| (window.clone(), *tab))
            .collect();
        for (window, stray) in strays {
            if state.window(window.as_str()).is_none() {
                self.forget_stray_rewrite(stray);
                let mut bridge = self.bridge.lock();
                bridge.strays.remove(&window);
                bridge.closing_tabs.insert(stray);
                drop(bridge);
                let _ = engine.close_now(stray);
                continue;
            }
            let Some(engine_window) = self.engine_window(&window) else {
                continue;
            };
            let adoption = engine.adopt_tab(engine_window, stray);
            if matches!(adoption, Ok(Adoption::Busy)) {
                self.retry_busy_adoption();
                continue;
            }
            let placeholder = {
                let mut bridge = self.bridge.lock();
                bridge.strays.remove(&window);
                bridge.placeholders.remove(&window)
            };
            match (adoption, placeholder) {
                (Ok(Adoption::Adopted), Some(placeholder)) => {
                    self.bind_tab(&placeholder, stray, &window);
                    self.apply_stray_rewrite(stray, Some(&placeholder));
                }
                (Ok(Adoption::Adopted), None) => self.apply_stray_rewrite(stray, None),
                _ => {
                    self.forget_stray_rewrite(stray);
                    log::info!(
                        "a private page couldn't move to its private window, so it reloads there"
                    );
                    self.bridge.lock().closing_tabs.insert(stray);
                    let _ = engine.close_now(stray);
                    self.mark_dirty();
                }
            }
        }
    }

    fn forget_page_views(&self, engine_tab: EngineTabId) {
        if let Some(side) = self.side() {
            let (view, devtools) = {
                let mut side = side.borrow_mut();
                (
                    side.views.remove(&engine_tab),
                    side.devtools.remove(&engine_tab),
                )
            };
            drop((view, devtools));
        }
    }

    fn adopt_moved_tabs(&self, state: &BrowserState, engine: &Arc<dyn BrowserEngine>) {
        let moved: Vec<(TabId, EngineTabId, WindowId)> = {
            let bridge = self.bridge.lock();
            bridge
                .tabs
                .iter()
                .filter_map(|(tab, engine_tab)| {
                    let listed = state.tab(tab.as_str())?;
                    let home = bridge.tab_home(tab)?;
                    (*home != listed.window_id)
                        .then(|| (tab.clone(), *engine_tab, listed.window_id.clone()))
                })
                .collect()
        };
        for (tab, engine_tab, target) in moved {
            let Some(engine_window) = self.engine_window(&target) else {
                continue;
            };
            match engine.adopt_tab(engine_window, engine_tab) {
                Ok(Adoption::Adopted) => {
                    self.bridge.lock().set_tab_home(tab, target);
                    self.forget_page_views(engine_tab);
                }
                Ok(Adoption::Busy) => self.retry_busy_adoption(),
                Ok(Adoption::Refused) | Err(_) => {
                    log::info!(
                        "{tab} couldn't move with its page, so it reloads in its new window"
                    );
                    self.retire_engine_tab(&tab, engine_tab, engine);
                }
            }
        }
    }

    pub(crate) fn retire_engine_tab(
        &self,
        tab: &TabId,
        engine_tab: EngineTabId,
        engine: &Arc<dyn BrowserEngine>,
    ) {
        self.note_shown_tab_closing(engine_tab);
        self.drop_tab_held_prompts(engine_tab);
        self.unbind_tab(tab);
        let confirmed = {
            let mut bridge = self.bridge.lock();
            bridge.closing_tabs.insert(engine_tab);
            if bridge.leave_states.get(&engine_tab)
                == Some(&crate::coordinator::LeaveState::Confirmed)
            {
                bridge.leave_states.remove(&engine_tab);
                true
            } else {
                false
            }
        };
        let closed = if confirmed {
            engine.close_now(engine_tab)
        } else {
            engine.close(engine_tab)
        };
        if let Err(problem) = closed
            && !problem.is_gone()
        {
            log::warn!("{tab}'s old page didn't close: {problem}");
        }
        self.schedule_memory_trim();
    }

    fn refresh_profile_bindings(&self, state: &BrowserState) {
        let mut abandoned = Vec::new();
        let cleared_settings = {
            let mut bridge = self.bridge.lock();
            let stale: Vec<ProfileId> = bridge
                .profile_keys
                .iter()
                .filter(|(profile, key)| {
                    !profile.is_incognito()
                        && (!state.profiles.contains_key(*profile)
                            || canonical_profile_folder(state, profile)
                                != chromium_profile_folder(key))
                })
                .map(|(profile, _)| profile.clone())
                .collect();
            let mut cleared_settings = false;
            for profile in &stale {
                bridge.bump_profile_generation(profile);
                bridge.forget_native_profile(profile);
                bridge.profile_failures.remove(profile);
                bridge.stale_profile_recoveries.remove(profile);
                bridge.profile_waits.remove(profile);
                bridge.settings_services.forget_profile(profile);
                abandoned.extend(bridge.new_tab_pages.forget_profile(profile));
                bridge.toolbar_snapshots.retain(|window, _| {
                    state
                        .window(window.as_str())
                        .is_none_or(|listed| &listed.profile_id != profile)
                });
                bridge.forget_profile_restores(state, profile);
                cleared_settings |= bridge.settings_data.forget_profile(profile);
            }
            if !stale.is_empty() {
                let keep_private =
                    |profile: &ProfileId| !stale.contains(&profile.incognito_original());
                bridge.profiles.retain_private(keep_private);
                let closed_loads: HashSet<_> = bridge
                    .extension_loads
                    .keys()
                    .chain(bridge.extension_watched.iter())
                    .chain(bridge.extension_lists.keys())
                    .filter(|profile| profile.is_incognito() && !keep_private(profile))
                    .cloned()
                    .collect();
                for profile in closed_loads {
                    bridge.forget_extension_load(&profile);
                }
                bridge
                    .profile_keys
                    .retain(|profile, _| !profile.is_incognito() || keep_private(profile));
                bridge
                    .profile_paths
                    .retain(|profile, _| !profile.is_incognito() || keep_private(profile));
                bridge
                    .profile_failures
                    .retain(|profile, _| !profile.is_incognito() || keep_private(profile));
                bridge
                    .profile_waits
                    .retain(|profile, _| !profile.is_incognito() || keep_private(profile));
                bridge.window_profiles.retain(|_, profile| {
                    !stale.contains(profile)
                        && !(profile.is_incognito()
                            && stale.contains(&profile.incognito_original()))
                });
            }
            cleared_settings
        };
        for tab in abandoned {
            self.clear_extension_wait(&tab);
        }
        if cleared_settings {
            self.signal.emit(ardia_ui::host_data::HostTopics::SYNC);
        }
    }

    fn close_vanished_tabs(&self, state: &BrowserState, engine: &Arc<dyn BrowserEngine>) {
        let current = self.store().snapshot();
        let gone: Vec<(TabId, EngineTabId)> = {
            let bridge = self.bridge.lock();
            bridge
                .tabs
                .iter()
                .filter(|(tab, _)| {
                    state.tab(tab.as_str()).is_none()
                        || changed_profile(
                            &current,
                            &bridge.profiles,
                            &bridge.profile_keys,
                            tab,
                            bridge.tab_profile(tab),
                        )
                        || bridge.tab_bindings.get(*tab).is_some_and(|bound| {
                            current
                                .tab(tab.as_str())
                                .is_some_and(|listed| listed.container_id != bound.container)
                        })
                })
                .map(|(tab, engine_tab)| (tab.clone(), *engine_tab))
                .collect()
        };
        for (tab, engine_tab) in gone {
            self.retire_engine_tab(&tab, engine_tab, engine);
        }
        let mut bridge = self.bridge.lock();
        bridge.forget_closed_tabs(state);
        crate::control_ops::tab_fork::forget_closed_clones(state);
        bridge
            .tab_pictures
            .release_unpainted(!state.windows.is_empty());
        let stale: Vec<TabId> = bridge
            .prompts
            .tabs()
            .into_iter()
            .filter(|tab| state.tab(tab.as_str()).is_none())
            .collect();
        for tab in &stale {
            bridge.prompts.forget_tab(tab);
            bridge.site.forget_tab(tab);
        }
        let ended = bridge
            .translate
            .forget_missing(|tab| state.tab(tab.as_str()).is_some());
        drop(bridge);
        crate::control_ops::challenge::forget_closed(state);
        if !ended.is_empty() {
            self.cancel_translations(ended);
        }
    }

    fn reconcile_page_slots(
        &self,
        window: &WindowId,
        engine_window: EngineWindowId,
        live: &[(TabId, EngineTabId)],
        engine: &dyn BrowserEngine,
    ) {
        let now = self.clock_now();
        let (frames, mut placed, holes, (radius, top_radius)) = {
            let bridge = self.bridge.lock();
            (
                bridge.page_slots.get(window).cloned().unwrap_or_default(),
                bridge.placed_slots.get(window).cloned().unwrap_or_default(),
                bridge.page_holes.get(window).cloned().unwrap_or_default(),
                bridge.page_radii.get(window).copied().unwrap_or((0.0, 0.0)),
            )
        };
        let wanted: HashMap<_, _> = frames
            .into_iter()
            .filter_map(|(tab, frame)| {
                live.iter()
                    .find(|(id, _)| id == &tab)
                    .map(|(_, id)| (*id, frame))
            })
            .collect();
        let gone: Vec<_> = placed
            .keys()
            .filter(|tab| !wanted.contains_key(tab))
            .copied()
            .collect();
        for tab in gone {
            let Some(placement) = placed.get_mut(&tab) else {
                continue;
            };
            match placement.try_update(None, now, |target| {
                engine.set_tab_slot(engine_window, tab, target.map(|target| target.frame), &[])
            }) {
                Some(Ok(())) | None => {}
                Some(Err(problem)) if problem.is_gone() => {}
                Some(Err(problem)) => {
                    log::debug!("{tab} couldn't leave its page slot: {problem}");
                }
            }
            if !placement.is_visible() {
                let mut bridge = self.bridge.lock();
                if bridge.engine_active.get(window) == Some(&tab) {
                    bridge.engine_active.remove(window);
                }
            }
            if *placement == SlotPlacement::Hidden {
                placed.remove(&tab);
            }
        }
        for (state_tab, tab) in live {
            let tab = *tab;
            let Some(frame) = wanted.get(&tab).copied() else {
                continue;
            };
            let tab_holes: Vec<ardia_engine::PageHole> = holes
                .iter()
                .filter(|(cut, _)| cut == state_tab)
                .map(|(_, hole)| *hole)
                .collect();
            let mut placement = placed.get(&tab).cloned().unwrap_or_default();
            let was_visible = placement.is_visible();
            let target = SlotTarget {
                frame,
                holes: tab_holes.clone(),
                radius,
                top_radius,
            };
            match placement.try_update(Some(target), now, |target| {
                let (radius, top_radius) = target
                    .map_or((0.0, 0.0), |target| (target.radius, target.top_radius));
                engine.set_tab_slot_rounded(
                    engine_window,
                    tab,
                    target.map(|target| target.frame),
                    &tab_holes,
                    radius,
                    top_radius,
                )
            }) {
                Some(Ok(())) => {
                    if !was_visible {
                        self.touch(window.clone());
                    }
                }
                Some(Err(problem)) if problem.is_gone() => {
                    let mut bridge = self.bridge.lock();
                    if bridge.engine_active.get(window) == Some(&tab) {
                        bridge.engine_active.remove(window);
                    }
                }
                Some(Err(problem)) => {
                    log::debug!("{tab} couldn't take its page slot: {problem}");
                }
                None => {}
            }
            if placement == SlotPlacement::Hidden {
                placed.remove(&tab);
            } else {
                placed.insert(tab, placement);
            }
        }
        let next_retry = placed.values().filter_map(SlotPlacement::retry_at).min();
        let mut bridge = self.bridge.lock();
        if placed.is_empty() {
            bridge.placed_slots.remove(window);
        } else {
            bridge.placed_slots.insert(window.clone(), placed);
        }
        if next_retry.is_none() {
            bridge.page_slot_retries.remove(window);
        }
        drop(bridge);
        if let Some(at) = next_retry {
            self.schedule_page_slot_retry(window, at, now);
        }
    }

    fn retry_busy_adoption(&self) {
        if std::mem::replace(&mut self.bridge.lock().busy_adoption_retry, true) {
            return;
        }
        let wait = self
            .clock()
            .sleep("ardia-busy-adoption-retry", BUSY_ADOPTION_RETRY);
        let me = self.weak();
        self.spawn_under(crate::counted::token(), async move {
            let _ = wait.await;
            if let Some(coordinator) = me.upgrade() {
                coordinator.bridge.lock().busy_adoption_retry = false;
                if !coordinator.is_shutting_down() {
                    coordinator.mark_dirty();
                }
            }
        });
    }

    fn schedule_page_slot_retry(&self, window: &WindowId, at: Instant, now: Instant) {
        let should_schedule = {
            let mut bridge = self.bridge.lock();
            if bridge
                .page_slot_retries
                .get(window)
                .is_some_and(|scheduled| *scheduled <= at)
            {
                false
            } else {
                bridge.page_slot_retries.insert(window.clone(), at);
                true
            }
        };
        if !should_schedule {
            return;
        }
        let delay = at.saturating_duration_since(now);
        let retry_window = window.clone();
        let started = self.later_under(
            "ardia-page-slot-retry",
            crate::counted::token(),
            delay,
            move |coordinator| {
                let quitting = coordinator.is_shutting_down();
                let retry = {
                    let mut bridge = coordinator.bridge.lock();
                    if bridge.page_slot_retries.get(&retry_window) != Some(&at) {
                        false
                    } else {
                        bridge.page_slot_retries.remove(&retry_window);
                        bridge
                            .placed_slots
                            .get(&retry_window)
                            .is_some_and(|slots| slots.values().any(SlotPlacement::needs_retry))
                    }
                };
                if retry && !quitting {
                    coordinator.mark_dirty();
                }
            },
        );
        if !started {
            let mut bridge = self.bridge.lock();
            if bridge.page_slot_retries.get(window) == Some(&at) {
                bridge.page_slot_retries.remove(window);
            }
        }
    }

    fn close_vanished_windows(&self, state: &BrowserState, engine: &Arc<dyn BrowserEngine>) {
        let gone: Vec<(WindowId, EngineWindowId)> = {
            let bridge = self.bridge.lock();
            bridge
                .windows
                .iter()
                .filter(|(window, _)| state.window(window.as_str()).is_none())
                .map(|(window, engine_window)| (window.clone(), *engine_window))
                .collect()
        };
        for (window, engine_window) in gone {
            let homed = self.bridge.lock().tabs_in_window(&window);
            for tab in &homed {
                self.unbind_tab(tab);
            }
            {
                let mut bridge = self.bridge.lock();
                bridge.windows.remove_left(&window);
                bridge
                    .closing_windows
                    .insert(engine_window, crate::counted::token());
                bridge.engine_active.remove(&window);
                bridge.deferred_activate.remove(&window);
                bridge.tab_switches.remove(&window);
                bridge.strip_follow.forget(&window);
                bridge.shown.remove(&window);
                bridge.page_slots.remove(&window);
                bridge.page_holes.remove(&window);
                bridge.page_radii.remove(&window);
                bridge.mounted_viewports.remove(&window);
                bridge.chrome_recoverable.remove(&window);
                bridge.mirror_escape_facts(&window);
                bridge.placed_slots.remove(&window);
                bridge.page_slot_retries.remove(&window);
                bridge.window_profiles.remove(&window);
                bridge.placeholders.remove(&window);
                bridge.gpui_requested.remove(&window);
                bridge.unattached.remove(&window);
                bridge.app_windows.remove(&window);
            }
            self.forget_closed_window(&window);
            self.rehome_waiting_links(&window, state, engine);
            if let Err(problem) = engine.close_window(engine_window)
                && !problem.is_gone()
            {
                log::warn!("{window}'s engine window didn't close: {problem}");
            }
            self.forget_hosted(engine_window);
            self.effect(ShellEffect::CloseWindow { window });
        }
        let utilities: Vec<WindowId> = {
            let bridge = self.bridge.lock();
            bridge
                .gpui_requested
                .iter()
                .filter(|window| state.window(window.as_str()).is_none())
                .filter(|window| bridge.windows.by_left(window).is_none())
                .cloned()
                .collect()
        };
        let mut bridge = self.bridge.lock();
        for window in utilities {
            if !bridge.gpui.contains_key(&window) {
                bridge.gpui_requested.remove(&window);
            }
        }
        let open_private = |profile: &ProfileId| {
            state
                .windows
                .values()
                .any(|window| &window.profile_id == profile)
        };
        let previous_paths = bridge.profile_paths.len();
        bridge.profiles.retain_private(open_private);
        bridge
            .profile_keys
            .retain(|profile, _| !profile.is_incognito() || open_private(profile));
        bridge
            .profile_paths
            .retain(|profile, _| !profile.is_incognito() || open_private(profile));
        if bridge.profile_paths.len() != previous_paths {
            bridge.media.autoplay.clear();
        }
        bridge
            .profile_failures
            .retain(|profile, _| !profile.is_incognito() || open_private(profile));
    }

    fn show_window_tabs(
        &self,
        state: &BrowserState,
        window: &BrowserWindow,
        engine: &Arc<dyn BrowserEngine>,
    ) -> WindowTabs {
        self.drop_stale_switch(&window.id, window.active_tab());
        let Some(engine_window) = self.engine_window(&window.id) else {
            return WindowTabs::Waiting;
        };
        let Some(profile) = self.resolve_profile(&window.profile_id) else {
            return if self.profile_unreachable(state, &window.profile_id) {
                WindowTabs::Unreachable
            } else {
                WindowTabs::Waiting
            };
        };
        let shown_profile = self.bridge.lock().window_profiles.get(&window.id).cloned();
        let set = shown_profile.as_ref() != Some(&window.profile_id);
        if set {
            match engine.set_active_profile(engine_window, Some(profile)) {
                Ok(()) => {
                    let mut bridge = self.bridge.lock();
                    bridge
                        .window_profiles
                        .insert(window.id.clone(), window.profile_id.clone());
                    let switched =
                        shown_profile.is_some() && window.kind != WindowKind::LittleArdia;
                    match window.active_tab().filter(|_| switched) {
                        Some(tab) => {
                            bridge.profile_switch_refocus.insert(
                                window.id.clone(),
                                (window.profile_id.clone(), tab.clone()),
                            );
                        }
                        None => {
                            bridge.profile_switch_refocus.remove(&window.id);
                        }
                    }
                }
                Err(problem) => {
                    log::warn!("{} couldn't show its profile: {problem}", window.id);
                    if self.handle_stale_profile(
                        engine.as_ref(),
                        profile,
                        &window.profile_id,
                        &problem,
                    ) {
                        return WindowTabs::Waiting;
                    }
                }
            }
        }
        let mut wanted = shown_tabs(state, window);
        let mounted = self
            .bridge
            .lock()
            .mounted_viewports
            .get(&window.id)
            .cloned()
            .unwrap_or_default();
        for tab in crate::tab_lifecycle::mounted_in(state, &window.id, &mounted) {
            if !wanted.contains(tab) {
                wanted.push(tab.clone());
            }
        }
        let mut live: Vec<(TabId, EngineTabId)> = Vec::new();
        for tab in &wanted {
            if !self.new_tab_page_ready(state, window, tab) {
                continue;
            }
            if let Some(engine_tab) =
                self.materialize(state, tab, &window.id, engine_window, engine)
            {
                live.push((tab.clone(), engine_tab));
            }
        }
        let app_owned = engine.app_owns_windows();
        if app_owned {
            self.reconcile_page_slots(&window.id, engine_window, &live, engine.as_ref());
        }
        let active = window
            .active_tab()
            .and_then(|tab| live.iter().find(|(shown, _)| shown == tab))
            .map(|(tab, engine_tab)| (tab, *engine_tab))
            .filter(|(_, tab)| {
                !app_owned
                    || self
                        .bridge
                        .lock()
                        .placed_slots
                        .get(&window.id)
                        .is_some_and(|slots| slots.get(tab).is_some_and(SlotPlacement::is_visible))
            });
        let tabs_shown =
            if active.is_some() || window.active_tab().is_none_or(crate::webkit::page::has) {
                WindowTabs::Started
            } else {
                WindowTabs::Waiting
            };
        let mut profile_page_shown = false;
        if let Some((tab, engine_tab)) = active {
            let (current, already_deferred) = {
                let bridge = self.bridge.lock();
                (
                    bridge.engine_active.get(&window.id).copied(),
                    bridge
                        .deferred_activate
                        .get(&window.id)
                        .is_some_and(|(_, pending, _, _)| *pending == engine_tab),
                )
            };
            if current == Some(engine_tab) {
                profile_page_shown = true;
                let latest = self.latest_active_tab(&window.id);
                let mut bridge = self.bridge.lock();
                bridge.deferred_activate.remove(&window.id);
                spend_tab_switch(
                    &mut bridge,
                    &window.id,
                    window.active_tab(),
                    latest.as_ref(),
                );
            } else if !already_deferred {
                if let Some(previous) = current {
                    self.cancel_scroll_for_engine_tab(previous);
                }
                if current.is_some()
                    && self.can_wake_into(&window.id, tab)
                    && let Some(seq) =
                        self.defer_tab_switch(&window.id, engine_window, engine_tab, tab)
                {
                    self.note_front_tab(&window.id, tab);
                    self.schedule_deferred_activate(window.id.clone(), seq);
                } else {
                    self.bridge.lock().deferred_activate.remove(&window.id);
                    profile_page_shown = self.activate_engine_tab(
                        &window.id,
                        engine,
                        engine_window,
                        engine_tab,
                        tab,
                        current,
                    );
                }
            }
        }
        let shown_now: Vec<TabId> = live.iter().map(|(tab, _)| tab.clone()).collect();
        let before = self
            .bridge
            .lock()
            .shown
            .insert(window.id.clone(), shown_now.clone())
            .unwrap_or_default();
        if profile_page_shown
            && let Some(tab) = window.active_tab()
            && self.take_profile_switch_refocus(window)
        {
            self.ask_to_refocus_page(tab);
        }
        for (tab, engine_tab) in &live {
            if !before.contains(tab) {
                let _ = engine.note_shown(*engine_tab, true);
                let _ = engine.tab_command(*engine_tab, ardia_engine::TabCommand::NoteInShownSlot);
                let _ = engine.tab_command(*engine_tab, ardia_engine::TabCommand::LoadIfNeeded);
            }
        }
        for tab in before.iter().filter(|tab| !shown_now.contains(tab)) {
            let shown_elsewhere = self
                .bridge
                .lock()
                .shown
                .iter()
                .any(|(other, tabs)| *other != window.id && tabs.contains(tab));
            if shown_elsewhere {
                continue;
            }
            self.note_tab_left_screen(tab);
            if let Some(engine_tab) = self.engine_tab(tab) {
                self.cancel_scroll_for_engine_tab(engine_tab);
                if !app_owned {
                    let _ = engine.note_shown(engine_tab, false);
                }
                let _ =
                    engine.tab_command(engine_tab, ardia_engine::TabCommand::ExitExclusiveAccess);
            }
        }
        self.follow_window_pages(state, window, engine_window);
        for tab in hidden_pages(state, window, &wanted) {
            if let Some(engine_tab) = self.engine_tab(&tab) {
                self.park_hidden_page(engine_window, engine_tab, false);
                continue;
            }
            let first = state
                .tab(tab.as_str())
                .is_some_and(|listed| self.strip_is_empty(state, &window.id, &listed.profile_id));
            if let Some(engine_tab) =
                self.materialize(state, &tab, &window.id, engine_window, engine)
            {
                let _ = engine.note_shown(engine_tab, false);
                self.park_hidden_page(engine_window, engine_tab, first);
            }
        }
        tabs_shown
    }

    fn activate_engine_tab(
        &self,
        window_id: &WindowId,
        engine: &Arc<dyn BrowserEngine>,
        engine_window: EngineWindowId,
        engine_tab: EngineTabId,
        active_tab: &TabId,
        current: Option<EngineTabId>,
    ) -> bool {
        let now = self.clock_now();
        match engine.activate_tab(engine_window, engine_tab) {
            Ok(()) => {
                {
                    let mut bridge = self.bridge.lock();
                    let left = current.and_then(|c| bridge.tabs.by_right(&c).cloned());
                    bridge.engine_active.insert(window_id.clone(), engine_tab);
                    bridge.strip_follow.sent(window_id, engine_tab, now);
                    bridge
                        .strip_follow
                        .switched(window_id, left, active_tab.clone(), now);
                }
                let latest = self.latest_active_tab(window_id);
                spend_tab_switch(
                    &mut self.bridge.lock(),
                    window_id,
                    Some(active_tab),
                    latest.as_ref(),
                );
                self.note_front_tab(window_id, active_tab);
                true
            }
            Err(problem) => {
                ardia_telemetry::counts::count("tab_strip_commands_refused");
                log::debug!("{window_id} couldn't show its tab: {problem}");
                let mut bridge = self.bridge.lock();
                let ticket = ticket_for(&mut bridge, window_id, active_tab);
                if !ticket.activation_retried {
                    ticket.activation_retried = true;
                    drop(bridge);
                    self.mark_dirty();
                }
                false
            }
        }
    }

    fn latest_active_tab(&self, window_id: &WindowId) -> Option<TabId> {
        self.store()
            .snapshot()
            .window(window_id.as_str())
            .and_then(|window| window.active_tab())
            .cloned()
    }

    fn can_wake_into(&self, window_id: &WindowId, tab_id: &TabId) -> bool {
        #[cfg(test)]
        if MANUAL_TAB_SWITCHES.get() {
            return true;
        }
        Self::CAN_WAKE_HIDDEN_PAGE
            && self.gpui_window(window_id).is_some()
            && ardia_ui::UiHost::page_frame(self, tab_id).is_some_and(|frame| frame.widget_hidden)
    }

    fn schedule_deferred_activate(&self, window_id: WindowId, seq: u64) {
        #[cfg(test)]
        if MANUAL_TAB_SWITCHES.get() {
            return;
        }
        let app = self.weak();
        crate::counted::schedule_under(
            "ardia-tab-activate",
            ardia_ui::window::switch_hold::SWITCH_ACTIVATE_AFTER,
            move || {
                if let Some(app) = app.upgrade() {
                    app.post_deferred_activate(window_id, seq);
                }
            },
        );
    }

    fn drop_stale_switch(&self, window_id: &WindowId, active: Option<&TabId>) {
        let mut bridge = self.bridge.lock();
        spend_tab_switch(&mut bridge, window_id, None, active);
        if let Some((_, _, pending, generation)) = bridge.deferred_activate.get(window_id)
            && !ticket_open(&bridge, window_id, pending, *generation)
        {
            bridge.deferred_activate.remove(window_id);
            ardia_telemetry::counts::count("tab_switch_stale_deferrals_dropped");
        }
    }

    pub(crate) fn tab_switch_ticket_for(&self, window_id: &WindowId, tab_id: &TabId) -> u64 {
        if self.latest_active_tab(window_id).as_ref() != Some(tab_id) {
            return 0;
        }
        let mut bridge = self.bridge.lock();
        if bridge.windows.by_left(window_id).is_none() {
            return 0;
        }
        ticket_for(&mut bridge, window_id, tab_id).generation
    }

    pub(crate) fn defer_tab_switch(
        &self,
        window_id: &WindowId,
        engine_window: EngineWindowId,
        engine_tab: EngineTabId,
        tab_id: &TabId,
    ) -> Option<u64> {
        let mut bridge = self.bridge.lock();
        let ticket = ticket_for(&mut bridge, window_id, tab_id);
        if ticket.released {
            ardia_telemetry::counts::count("tab_switch_released_before_deferral");
            return None;
        }
        let generation = ticket.generation;
        bridge.deferred_activate.insert(
            window_id.clone(),
            (engine_window, engine_tab, tab_id.clone(), generation),
        );
        Some(generation)
    }

    pub(crate) fn release_tab_switch(&self, window_id: &WindowId, tab_id: &TabId, ticket: u64) {
        let deferred = {
            let mut bridge = self.bridge.lock();
            let deferred = bridge.deferred_activate.get(window_id).is_some_and(
                |(_, _, pending, generation)| pending == tab_id && *generation == ticket,
            );
            let Some(open) = bridge
                .tab_switches
                .get_mut(window_id)
                .filter(|open| open.tab == *tab_id && open.generation == ticket)
            else {
                return;
            };
            open.released = true;
            deferred
        };
        if deferred {
            self.flush_deferred_activate(window_id, Some(ticket));
        }
    }

    fn take_profile_switch_refocus(&self, window: &BrowserWindow) -> bool {
        self.bridge
            .lock()
            .profile_switch_refocus
            .remove(&window.id)
            .is_some_and(|(profile, tab)| {
                profile == window.profile_id && window.active_tab() == Some(&tab)
            })
    }

    pub(crate) fn flush_deferred_activate(&self, window_id: &WindowId, expected_seq: Option<u64>) {
        if self.is_shutting_down() {
            return;
        }
        let pending = {
            let mut bridge = self.bridge.lock();
            let Some(entry) = bridge.deferred_activate.get(window_id) else {
                return;
            };
            if expected_seq.is_some_and(|seq| entry.3 != seq) {
                return;
            }
            if !ticket_open(&bridge, window_id, &entry.2, entry.3) {
                bridge.deferred_activate.remove(window_id);
                return;
            }
            let Some((engine_window, engine_tab, tab, _)) =
                bridge.deferred_activate.remove(window_id)
            else {
                return;
            };
            let current = bridge.engine_active.get(window_id).copied();
            if current == Some(engine_tab)
                || bridge.windows.by_left(window_id) != Some(&engine_window)
                || bridge.tabs.by_left(&tab) != Some(&engine_tab)
            {
                return;
            }
            (engine_window, engine_tab, tab, current)
        };
        let state = self.store().snapshot();
        if state
            .window(window_id.as_str())
            .and_then(|window| window.active_tab())
            != Some(&pending.2)
        {
            return;
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let shown = self.activate_engine_tab(
            window_id, &engine, pending.0, pending.1, &pending.2, pending.3,
        );
        if shown {
            self.bridge.lock().profile_switch_refocus.remove(window_id);
            self.ask_to_refocus_page(&pending.2);
        }
    }

    pub(crate) fn forget_engine_profile(&self, engine_profile: EngineProfileId) -> Vec<ProfileId> {
        self.close_blocker_for_profile(engine_profile);
        let state = self.store().snapshot();
        let mut bridge = self.bridge.lock();
        bridge
            .lifecycle
            .profiles
            .orphaned
            .retain(|_, current| *current != engine_profile);
        let forgotten = bridge.profiles.forget_engine(engine_profile);
        for profile in &forgotten {
            bridge.bump_profile_generation(profile);
            bridge.profile_keys.remove(profile);
            if let Some(path) = bridge.profile_paths.remove(profile) {
                bridge.downloads_watched.remove(&path);
            }
            bridge.history_loaded.remove(profile);
            bridge.forget_extension_load(profile);
            bridge.settings_services.forget_profile(profile);
            bridge.settings_data.forget_profile(profile);
            bridge.toolbar_snapshots.retain(|window, _| {
                state
                    .window(window.as_str())
                    .is_none_or(|listed| &listed.profile_id != profile)
            });
            bridge
                .window_profiles
                .retain(|_, current| current != profile);
            bridge.forget_profile_restores(&state, profile);
            if state.profiles.contains_key(profile) {
                let raw = state.engine_profile(profile);
                let canonical = chromium_profile_folder(&raw);
                bridge.bookmark_sync.forget_engine(&raw);
                bridge.bookmark_sync.forget_engine(&canonical);
            }
        }
        forgotten
    }

    pub(crate) fn forget_profile_binding(&self, profile: &ProfileId) {
        let state = self.store().snapshot();
        let mut bridge = self.bridge.lock();
        bridge.bump_profile_generation(profile);
        bridge.profiles.forget(profile);
        bridge.profile_keys.remove(profile);
        bridge.profile_paths.remove(profile);
        bridge.profile_waits.remove(profile);
        bridge.profile_failures.remove(profile);
        bridge.stale_profile_recoveries.remove(profile);
        bridge.history_loaded.remove(profile);
        bridge.forget_extension_load(profile);
        bridge.settings_services.forget_profile(profile);
        bridge.settings_data.forget_profile(profile);
        let abandoned = bridge.new_tab_pages.forget_profile(profile);
        bridge.toolbar_snapshots.retain(|window, _| {
            state
                .window(window.as_str())
                .is_none_or(|listed| &listed.profile_id != profile)
        });
        bridge.forget_profile_restores(&state, profile);
        if !profile.is_incognito() {
            let keep_private = |other: &ProfileId| other.incognito_original() != *profile;
            bridge.profiles.retain_private(keep_private);
            let closed_loads: HashSet<_> = bridge
                .extension_loads
                .keys()
                .chain(bridge.extension_watched.iter())
                .chain(bridge.extension_lists.keys())
                .filter(|other| other.is_incognito() && !keep_private(other))
                .cloned()
                .collect();
            for private in closed_loads {
                bridge.forget_extension_load(&private);
            }
            bridge
                .profile_keys
                .retain(|other, _| !other.is_incognito() || keep_private(other));
            bridge
                .profile_paths
                .retain(|other, _| !other.is_incognito() || keep_private(other));
            bridge
                .profile_failures
                .retain(|other, _| !other.is_incognito() || keep_private(other));
            bridge
                .stale_profile_recoveries
                .retain(|other, _| !other.is_incognito() || keep_private(other));
            bridge
                .profile_waits
                .retain(|other, _| !other.is_incognito() || keep_private(other));
            let private_ids: Vec<ProfileId> = state
                .windows
                .values()
                .filter(|window| {
                    window.profile_id.is_incognito() && !keep_private(&window.profile_id)
                })
                .map(|window| window.profile_id.clone())
                .collect();
            for private in &private_ids {
                bridge.bump_profile_generation(private);
            }
            bridge.window_profiles.retain(|_, current| {
                current != profile
                    && !(current.is_incognito() && current.incognito_original() == *profile)
            });
        } else {
            bridge
                .window_profiles
                .retain(|_, current| current != profile);
        }
        drop(bridge);
        for tab in abandoned {
            self.clear_extension_wait(&tab);
        }
    }

    pub(crate) fn clear_profile_failures(&self, profile: &ProfileId) {
        let mut bridge = self.bridge.lock();
        bridge.profile_failures.remove(profile);
        bridge.stale_profile_recoveries.remove(profile);
        if profile.is_incognito() {
            let original = profile.incognito_original();
            bridge.profile_failures.remove(&original);
            bridge.stale_profile_recoveries.remove(&original);
        }
    }

    pub(crate) fn recover_stale_engine_profile(
        &self,
        engine_profile: EngineProfileId,
        profile: &ProfileId,
    ) {
        if self.engine_profile(profile) != Some(engine_profile) {
            return;
        }
        let state = self.store().snapshot();
        let folder = if profile.is_incognito() {
            profile.as_str().to_owned()
        } else {
            canonical_profile_folder(&state, profile)
        };
        let forgotten = self.forget_engine_profile(engine_profile);
        let exhausted = {
            let mut bridge = self.bridge.lock();
            let attempts = bridge
                .stale_profile_recoveries
                .entry(profile.clone())
                .or_insert(0);
            *attempts += 1;
            let exhausted = *attempts > PROFILE_ATTEMPTS;
            if exhausted {
                bridge.recovering_stale_folders.remove(&folder);
                bridge
                    .profile_failures
                    .insert(profile.clone(), PROFILE_ATTEMPTS);
                for space in &forgotten {
                    bridge
                        .profile_failures
                        .insert(space.clone(), PROFILE_ATTEMPTS);
                }
            } else {
                bridge.recovering_stale_folders.insert(folder);
                bridge.profile_failures.remove(profile);
                for space in &forgotten {
                    bridge.profile_failures.remove(space);
                }
            }
            exhausted
        };
        if exhausted {
            log::warn!(
                "{profile} stopped recovering after {PROFILE_ATTEMPTS} consecutive stale engine profile failures"
            );
            return;
        }
        self.mark_dirty();
    }

    fn note_recovered_stale_profile(&self, folder: &str) {
        if self.bridge.lock().recovering_stale_folders.remove(folder) {
            ardia_telemetry::counts::count("stale_engine_profiles_recovered");
        }
    }

    fn handle_stale_profile(
        &self,
        engine: &dyn BrowserEngine,
        engine_profile: EngineProfileId,
        profile: &ProfileId,
        problem: &EngineError,
    ) -> bool {
        if !matches!(problem, EngineError::UnknownProfile(_))
            && !engine_profile_gone(engine, engine_profile)
        {
            return false;
        }
        self.recover_stale_engine_profile(engine_profile, profile);
        let _ = self.resolve_profile(profile);
        true
    }

    fn shared_loaded_profile(
        &self,
        state: &BrowserState,
        canonical_folder: &str,
        engine: &dyn BrowserEngine,
    ) -> Option<EngineProfileId> {
        let candidate = {
            let bridge = self.bridge.lock();
            bridge.profiles.iter().find_map(|(other, id)| {
                (!other.is_incognito()
                    && state.profiles.contains_key(other)
                    && canonical_profile_folder(state, other) == canonical_folder)
                    .then_some((other.clone(), id))
            })
        };
        if let Some((other, id)) = candidate {
            return match engine.profile_info(id) {
                Ok(info) if !info.destroyed => Some(id),
                Ok(_) => {
                    self.recover_stale_engine_profile(id, &other);
                    None
                }
                Err(problem) => {
                    if problem.is_gone() {
                        self.recover_stale_engine_profile(id, &other);
                    }
                    None
                }
            };
        }
        let orphaned = self
            .bridge
            .lock()
            .lifecycle
            .profiles
            .orphaned
            .get(canonical_folder)
            .copied()?;
        match engine.profile_info(orphaned) {
            Ok(info) if !info.destroyed => Some(orphaned),
            Ok(_) => {
                self.forget_engine_profile(orphaned);
                None
            }
            Err(problem) => {
                if problem.is_gone() {
                    self.forget_engine_profile(orphaned);
                }
                None
            }
        }
    }

    fn sync_profile_scripts(&self, profile: &ProfileId) {
        self.sync_user_scripts();
        if Self::PRELOAD_MENU_EXTENSIONS && !profile.is_incognito() {
            self.fetch_extensions(profile);
        }
    }

    pub(crate) fn resolve_profile(&self, profile: &ProfileId) -> Option<EngineProfileId> {
        let state = self.store().snapshot();
        if !profile.is_incognito() {
            self.refresh_profile_bindings(&state);
        }
        if let Some(known) = self.engine_profile(profile) {
            return Some(known);
        }
        {
            let bridge = self.bridge.lock();
            if bridge.profile_waits.contains_key(profile)
                || bridge.profile_failures.get(profile).copied().unwrap_or(0) >= PROFILE_ATTEMPTS
            {
                return None;
            }
        }
        let engine = self.engine()?;
        let (reply, expected): (Reply<EngineProfileId>, ExpectedProfile) = if profile.is_incognito()
        {
            let original_profile = profile.incognito_original();
            let original_engine = self.resolve_profile(&original_profile)?;
            let expected_folder = self.store().snapshot().engine_profile(&original_profile);
            (
                engine.off_the_record_profile(original_engine),
                ExpectedProfile::Private {
                    original: original_profile,
                    original_engine,
                    expected_folder,
                },
            )
        } else {
            if !state.profiles.contains_key(profile) {
                return None;
            }
            let folder = state.engine_profile(profile);
            let wanted = chromium_profile_folder(&folder);
            let loaded = self
                .shared_loaded_profile(&state, &wanted, engine.as_ref())
                .or_else(|| {
                    engine.default_profile().ok().filter(|id| {
                        engine.profile_info(*id).is_ok_and(|info| {
                            !info.destroyed
                                && std::path::Path::new(&info.path)
                                    .file_name()
                                    .is_some_and(|name| name == wanted.as_str())
                        })
                    })
                });
            if let Some(id) = loaded {
                {
                    let mut bridge = self.bridge.lock();
                    bridge.bind_loaded_profile(profile, id);
                    bridge.profile_keys.insert(profile.clone(), folder);
                    bridge.profile_failures.remove(profile);
                    bridge.lifecycle.profiles.orphaned.remove(&wanted);
                    bridge
                        .lifecycle
                        .profiles
                        .orphaned
                        .retain(|_, current| *current != id);
                }
                self.note_recovered_stale_profile(&wanted);
                self.content_blocker_profile_loaded(profile, id);
                self.watch_chromium_groups(profile);
                self.note_profile_loaded(profile);
                self.note_profile_reloaded(profile);
                self.page_icons_profile_opened();
                self.sync_profile_scripts(profile);
                self.push_memory_saver();
                self.wake_lifecycle();
                return Some(id);
            }
            self.note_profile_reopening(&wanted);
            (
                engine.load_profile(&wanted),
                ExpectedProfile::Regular(folder),
            )
        };
        let wait_id = {
            let mut bridge = self.bridge.lock();
            bridge.next_profile_wait = bridge.next_profile_wait.wrapping_add(1).max(1);
            let wait_id = bridge.next_profile_wait;
            bridge.profile_waits.insert(profile.clone(), wait_id);
            wait_id
        };
        let me = self.weak();
        let wanted = profile.clone();
        self.spawn(async move {
            let result = reply.await;
            if let Some(me) = me.upgrade() {
                me.profile_ready(&wanted, wait_id, expected, result);
                me.wake_profile_load_waiters(&wanted);
            }
        });
        self.engine_profile(profile)
    }

    pub fn service_profile_dir(&self, profile: &ProfileId) -> Option<String> {
        let engine_profile = self.engine_profile(profile)?;
        let engine = self.engine()?;
        let cached = self.bridge.lock().profile_paths.get(profile).cloned();
        if let Some(path) = cached {
            return match engine.profile_info(engine_profile) {
                Ok(info) if !info.destroyed => Some(path),
                Ok(_) => {
                    self.recover_stale_engine_profile(engine_profile, profile);
                    None
                }
                Err(problem) => {
                    if problem.is_gone() {
                        self.recover_stale_engine_profile(engine_profile, profile);
                    }
                    None
                }
            };
        }
        let info = match engine.profile_info(engine_profile) {
            Ok(info) if !info.destroyed => info,
            Ok(_) => {
                self.recover_stale_engine_profile(engine_profile, profile);
                return None;
            }
            Err(problem) => {
                if problem.is_gone() {
                    self.recover_stale_engine_profile(engine_profile, profile);
                }
                return None;
            }
        };
        if info.path.is_empty() {
            return None;
        }
        self.bridge
            .lock()
            .profile_paths
            .insert(profile.clone(), info.path.clone());
        Some(info.path)
    }

    pub(crate) fn release_if_unreferenced_folder(
        &self,
        folder: &str,
        engine_profile: EngineProfileId,
    ) {
        if !crate::idle_profiles::unloadable(folder) {
            return;
        }
        let state = self.store().snapshot();
        let still_referenced = {
            let bridge = self.bridge.lock();
            bridge.profiles.iter().any(|(_, id)| id == engine_profile)
                || bridge.profile_waits.keys().any(|waiting| {
                    state.profiles.contains_key(waiting)
                        && canonical_profile_folder(&state, waiting) == folder
                })
        };
        if still_referenced {
            return;
        }
        let still_mapped = state
            .profiles
            .keys()
            .any(|other| canonical_profile_folder(&state, other) == folder);
        if still_mapped {
            {
                let mut bridge = self.bridge.lock();
                bridge
                    .lifecycle
                    .profiles
                    .orphaned
                    .insert(folder.to_owned(), engine_profile);
                bridge
                    .lifecycle
                    .profiles
                    .had_pages
                    .insert(folder.to_owned());
            }
            self.wake_lifecycle();
            return;
        }
        let engine = self.engine().filter(|engine| engine.is_started());
        self.release_abandoned_engine_profile(folder, engine_profile, engine.as_deref());
    }

    pub(crate) fn profile_ready(
        &self,
        profile: &ProfileId,
        wait_id: u64,
        expected: ExpectedProfile,
        result: Result<EngineProfileId, EngineError>,
    ) {
        let current_wait = {
            let mut bridge = self.bridge.lock();
            if bridge.profile_waits.get(profile) == Some(&wait_id) {
                bridge.profile_waits.remove(profile);
                true
            } else {
                false
            }
        };
        if !current_wait {
            if let Ok(id) = result
                && let ExpectedProfile::Regular(folder) = &expected
            {
                self.release_if_unreferenced_folder(&chromium_profile_folder(folder), id);
            }
            self.mark_dirty();
            return;
        }
        match result {
            Ok(id) => {
                let current = self.store().snapshot();
                let canonical = match &expected {
                    ExpectedProfile::Regular(folder) => chromium_profile_folder(folder),
                    ExpectedProfile::Private { .. } => profile.as_str().to_owned(),
                };
                if let Some(engine) = self.engine() {
                    let Ok(info) = engine.profile_info(id) else {
                        self.profile_failed(profile, &EngineError::UnknownProfile(id));
                        return;
                    };
                    if info.destroyed {
                        self.profile_failed(profile, &EngineError::UnknownProfile(id));
                        return;
                    }
                    if let ExpectedProfile::Regular(_) = &expected
                        && !info.path.is_empty()
                        && std::path::Path::new(&info.path).file_name()
                            != Some(std::ffi::OsStr::new(canonical.as_str()))
                    {
                        self.profile_failed(
                            profile,
                            &EngineError::failed(format!(
                                "profile path {} does not match {canonical}",
                                info.path
                            )),
                        );
                        return;
                    }
                }
                let valid = {
                    let mut bridge = self.bridge.lock();
                    let still_matches = match &expected {
                        ExpectedProfile::Regular(folder) => {
                            current.profiles.contains_key(profile)
                                && canonical_profile_folder(&current, profile)
                                    == chromium_profile_folder(folder)
                        }
                        ExpectedProfile::Private {
                            original,
                            original_engine,
                            expected_folder,
                        } => {
                            current.profiles.contains_key(original)
                                && canonical_profile_folder(&current, original)
                                    == chromium_profile_folder(expected_folder)
                                && bridge.profiles.engine_of(original) == Some(*original_engine)
                        }
                    };
                    if still_matches {
                        bridge.bind_loaded_profile(profile, id);
                        bridge.profile_failures.remove(profile);
                        bridge.lifecycle.profiles.orphaned.remove(&canonical);
                        bridge
                            .lifecycle
                            .profiles
                            .orphaned
                            .retain(|_, current| *current != id);
                        if let ExpectedProfile::Regular(folder) = &expected {
                            bridge.profile_keys.insert(profile.clone(), folder.clone());
                        }
                    }
                    still_matches
                };
                if !valid {
                    if let ExpectedProfile::Regular(_) = &expected {
                        self.release_if_unreferenced_folder(&canonical, id);
                    }
                    self.mark_dirty();
                    return;
                }
                self.note_recovered_stale_profile(&canonical);
                self.content_blocker_profile_loaded(profile, id);
                self.sync_profile_scripts(profile);
                self.wake_lifecycle();
                if !profile.is_incognito() {
                    self.push_memory_saver();
                }
                self.mark_dirty();
                self.watch_chromium_groups(profile);
                self.note_profile_loaded(profile);
                self.note_profile_reloaded(profile);
                self.page_icons_profile_opened();
            }
            Err(problem) => {
                if let ExpectedProfile::Private {
                    original,
                    original_engine,
                    ..
                } = &expected
                    && (matches!(problem, EngineError::UnknownProfile(id) if id == *original_engine)
                        || self.engine().is_some_and(|engine| {
                            engine_profile_gone(engine.as_ref(), *original_engine)
                        }))
                {
                    self.recover_stale_engine_profile(*original_engine, original);
                    let _ = self.resolve_profile(original);
                    self.mark_dirty();
                    return;
                }
                self.profile_failed(profile, &problem);
            }
        }
    }

    fn profile_failed(&self, profile: &ProfileId, problem: &EngineError) {
        log::warn!("{profile} didn't load in the engine: {problem}");
        *self
            .bridge
            .lock()
            .profile_failures
            .entry(profile.clone())
            .or_default() += 1;
        self.mark_dirty();
    }

    pub(crate) fn materialize(
        &self,
        state: &BrowserState,
        tab: &TabId,
        window: &WindowId,
        engine_window: EngineWindowId,
        engine: &Arc<dyn BrowserEngine>,
    ) -> Option<EngineTabId> {
        if state
            .tab(tab.as_str())
            .is_some_and(|t| matches!(t.page.kind, PageKind::Frozen { .. }))
        {
            return None;
        }
        if self.materialize_webkit(state, tab) {
            return None;
        }
        if let Some(known) = self.engine_tab(tab) {
            return Some(known);
        }
        {
            let bridge = self.bridge.lock();
            let runtime = bridge.runtime(tab);
            if runtime.engine.pending_restore.is_some()
                || runtime.closing
                || bridge.placeholders.get(window) == Some(tab)
            {
                return None;
            }
        }
        let listed = state.tab(tab.as_str())?;
        let profile = self.resolve_profile(&listed.profile_id)?;
        let restore = listed
            .page
            .pending_restore()
            .filter(|_| !listed.is_incognito())
            .map(str::to_owned);
        if let Some(key) = restore {
            self.restore_through_engine(tab, &key, &listed.profile_id, engine);
            return None;
        }
        if self.restore_saved_history(listed, &listed.id, engine) {
            return None;
        }
        if self.engine_profile(&listed.profile_id) != Some(profile) {
            let _ = self.resolve_profile(&listed.profile_id);
            return None;
        }
        let url = listed
            .live
            .navigation
            .clone()
            .unwrap_or_else(|| listed.url.clone());
        let internal = ardia_ui::InternalPage::of(&url);
        let url = if internal.is_some() {
            String::new()
        } else {
            engine_restore_url(&url)
        };
        match engine.open_tab(
            engine_window,
            OpenTab {
                url,
                profile,
                foreground: false,
                container: listed.container_id.as_ref().map(ToString::to_string),
            },
        ) {
            Ok(engine_tab) => {
                self.bind_tab_in(tab, engine_tab, window, Some(profile));
                self.note_page_opened(listed);
                self.tag_for_restore(tab, engine_tab, &listed.profile_id, engine);
                if let Some(page) = internal {
                    self.show_internal_page(tab, &page);
                }
                Some(engine_tab)
            }
            Err(problem) => {
                log::warn!("{tab} couldn't open its page: {problem}");
                self.handle_stale_profile(engine.as_ref(), profile, &listed.profile_id, &problem);
                None
            }
        }
    }

    pub(crate) fn begin_restore(&self, tab: &TabId) -> u64 {
        let mut bridge = self.bridge.lock();
        bridge.next_restore += 1;
        let generation = bridge.next_restore;
        bridge.runtime_mut(tab).engine.pending_restore = Some(generation);
        generation
    }

    fn restore_through_engine(
        &self,
        tab: &TabId,
        key: &str,
        profile: &ProfileId,
        engine: &Arc<dyn BrowserEngine>,
    ) {
        let Some(folder) = self.service_profile_dir(profile) else {
            return;
        };
        let generation = self.begin_restore(tab);
        let reply = engine.call_service(
            "ac_tab_restore_take",
            &folder,
            &json!({ "key": key, "keep": true }).to_string(),
        );
        let engine = engine.clone();
        let me = self.weak();
        let tab = tab.clone();
        let key = TabId::new(key);
        self.spawn(async move {
            let saved = reply.await.ok();
            let entry = saved
                .as_ref()
                .and_then(|reply| reply.get("entry"))
                .and_then(Value::as_i64);
            if let Some(me) = me.upgrade()
                && me.finish_reopen_restore(&tab, &key, generation, saved, &folder, &engine)
                && let Some(entry) = entry
            {
                let _ = engine
                    .call_service(
                        "ac_tab_restore_forget",
                        &folder,
                        &json!({ "entry": entry }).to_string(),
                    )
                    .await;
            }
        });
    }

    pub(crate) fn finish_restore(
        &self,
        tab: &TabId,
        generation: u64,
        saved: Option<Value>,
    ) -> bool {
        {
            let mut bridge = self.bridge.lock();
            let Some(runtime) = bridge.tab_runtime.get_mut(tab) else {
                return false;
            };
            if runtime.engine.pending_restore != Some(generation) {
                return false;
            }
            runtime.engine.pending_restore = None;
        }
        let state = self.store().snapshot();
        let (Some(listed), Some(engine)) = (state.tab(tab.as_str()), self.engine()) else {
            return false;
        };
        if matches!(listed.page.kind, PageKind::Asleep | PageKind::Frozen { .. })
            || self.engine_tab(tab).is_some()
            || !engine.is_started()
        {
            return false;
        }
        let hidden = state
            .window(listed.window_id.as_str())
            .is_none_or(|window| !shown_tabs(&state, window).contains(tab));
        if hidden && listed.page.kind == PageKind::Idle && listed.live.navigation.is_none() {
            let bridge = self.bridge.lock();
            let mounted = bridge
                .mounted_viewports
                .get(&listed.window_id)
                .is_some_and(|tabs| tabs.contains(tab));
            if !mounted && !bridge.hard_reload_on_bind(tab) {
                return false;
            }
        }
        let (Some(engine_window), Some(profile)) = (
            self.engine_window(&listed.window_id),
            self.engine_profile(&listed.profile_id),
        ) else {
            self.mark_dirty();
            return false;
        };
        let state_text = saved
            .as_ref()
            .and_then(|value| value.get("state"))
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty());
        let into_empty_strip = self.strip_is_empty(&state, &listed.window_id, &listed.profile_id);
        let reopening = listed.page.pending_restore().is_some();
        let restored = match state_text {
            Some(text) => match engine.restore_tab(
                engine_window,
                Some(text),
                profile,
                false,
                listed.container_id.as_ref().map(|id| id.as_str()),
            ) {
                Ok(tab) => tab,
                Err(problem) => {
                    log::warn!("{tab} couldn't restore its saved page: {problem}");
                    if self.handle_stale_profile(
                        engine.as_ref(),
                        profile,
                        &listed.profile_id,
                        &problem,
                    ) {
                        return false;
                    }
                    None
                }
            },
            None => None,
        };
        if let Some(engine_tab) = restored {
            let _ = engine.tab_command(engine_tab, ardia_engine::TabCommand::LoadIfNeeded);
        }
        let navigation = listed.live.navigation.clone().filter(|url| !url.is_empty());
        let internal = ardia_ui::InternalPage::of(navigation.as_deref().unwrap_or(&listed.url));
        let navigation = navigation.filter(|_| internal.is_none());
        if !reopening && saved.is_some() && internal.is_none() {
            ardia_telemetry::counts::count(if restored.is_some() {
                crate::saved_history::LAUNCH_HISTORY_RESTORED
            } else {
                crate::saved_history::LAUNCH_HISTORY_MISSING
            });
        }
        let engine_tab = match restored {
            Some(engine_tab) => {
                if let Some(url) = navigation.as_deref() {
                    let target = engine_restore_url(url);
                    if !target.is_empty()
                        && let Err(problem) = engine.load_url(engine_tab, &target, true)
                    {
                        log::warn!("{tab} couldn't load {url} after it was restored: {problem}");
                    }
                }
                Some(engine_tab)
            }
            None => match engine.open_tab(
                engine_window,
                OpenTab {
                    url: match &internal {
                        None => {
                            engine_restore_url(&navigation.unwrap_or_else(|| listed.url.clone()))
                        }
                        Some(_) => String::new(),
                    },
                    profile,
                    foreground: false,
                    container: listed.container_id.as_ref().map(ToString::to_string),
                },
            ) {
                Ok(engine_tab) => Some(engine_tab),
                Err(problem) => {
                    log::warn!("{tab} couldn't reopen its page: {problem}");
                    self.handle_stale_profile(
                        engine.as_ref(),
                        profile,
                        &listed.profile_id,
                        &problem,
                    );
                    None
                }
            },
        };
        if let Some(engine_tab) = engine_tab {
            self.bind_tab(tab, engine_tab, &listed.window_id);
            if hidden {
                let _ = engine.note_shown(engine_tab, false);
                self.park_hidden_page(
                    engine_window,
                    engine_tab,
                    into_empty_strip && restored.is_none(),
                );
            }
            self.tag_for_restore(tab, engine_tab, &listed.profile_id, &engine);
            if reopening && internal.is_none() {
                self.bridge
                    .lock()
                    .lifecycle
                    .reopening
                    .insert(tab.clone(), crate::counted::token());
            }
            if let Some(page) = internal.as_ref() {
                self.show_internal_page(tab, page);
            }
        }
        self.mark_dirty();
        restored.is_some()
    }

    pub(crate) fn note_reopened_page(&self, event: &EngineEvent) {
        let (EngineEvent::UrlChanged {
            tab: engine_tab, ..
        }
        | EngineEvent::NavigationStateChanged {
            tab: engine_tab, ..
        }) = event
        else {
            return;
        };
        let Some(tab) = self.state_tab(*engine_tab) else {
            return;
        };
        if !self.bridge.lock().lifecycle.reopening.contains_key(&tab) {
            return;
        }
        let Some(info) = self
            .engine()
            .and_then(|engine| engine.tab_info(*engine_tab).ok())
        else {
            return;
        };
        if info.url.is_empty() || ardia_state::tabs::is_blank_address(&info.url) {
            return;
        }
        let Some(consent) = self.bridge.lock().lifecycle.reopening.remove(&tab) else {
            return;
        };
        ardia_telemetry::counts::add_for(consent.as_ref(), "reopened_pages", 1);
        if info.can_go_back {
            ardia_telemetry::counts::add_for(consent.as_ref(), "reopened_pages_with_back", 1);
        }
    }

    fn tag_for_restore(
        &self,
        tab: &TabId,
        engine_tab: EngineTabId,
        profile: &ProfileId,
        engine: &Arc<dyn BrowserEngine>,
    ) {
        if profile.is_incognito() {
            return;
        }
        self.bridge
            .lock()
            .lifecycle
            .history_bound
            .insert(tab.clone());
        let Ok(info) = engine.tab_info(engine_tab) else {
            return;
        };
        self.note_group_tab(tab, &info);
        let Some(folder) = self.service_profile_dir(profile) else {
            return;
        };
        let reply = engine.call_service(
            "ac_tab_restore_tag",
            &folder,
            &json!({ "tab": info.tab_id, "key": tab.as_str() }).to_string(),
        );
        self.spawn(async move {
            if let Err(problem) = reply.await {
                log::debug!("the page couldn't be tagged for reopening: {problem}");
            }
        });
    }

    pub(crate) fn bind_tab(&self, tab: &TabId, engine_tab: EngineTabId, window: &WindowId) {
        self.bind_tab_in(tab, engine_tab, window, None);
    }

    pub(crate) fn bind_tab_seen(
        &self,
        tab: &TabId,
        engine_tab: EngineTabId,
        window: &WindowId,
        seen: &ardia_engine::TabInfo,
        page: PageUpdate,
    ) {
        let seen = (seen.tab_id > 0).then_some(seen);
        self.bind_tab_with(tab, engine_tab, window, None, seen, page);
    }

    pub(crate) fn bind_tab_in(
        &self,
        tab: &TabId,
        engine_tab: EngineTabId,
        window: &WindowId,
        known_profile: Option<EngineProfileId>,
    ) {
        self.bind_tab_with(
            tab,
            engine_tab,
            window,
            known_profile,
            None,
            PageUpdate::default(),
        );
    }

    fn bind_tab_with(
        &self,
        tab: &TabId,
        engine_tab: EngineTabId,
        window: &WindowId,
        known_profile: Option<EngineProfileId>,
        seen: Option<&ardia_engine::TabInfo>,
        page: PageUpdate,
    ) {
        let state = self.store().snapshot();
        let engine = self.engine();
        let listed = state.tab(tab.as_str());
        let resuming = listed.is_some_and(|tab| crate::media::can_resume_discarded_page(tab));
        let native = if known_profile.is_none() || resuming {
            seen.cloned().or_else(|| {
                engine
                    .as_ref()
                    .and_then(|engine| engine.tab_info(engine_tab).ok())
            })
        } else {
            None
        };
        let profile = known_profile
            .or_else(|| native.as_ref().and_then(|info| info.profile))
            .or_else(|| self.bridge.lock().profiles.engine_of(&listed?.profile_id));
        let (replaced, woke) = {
            let mut bridge = self.bridge.lock();
            let prev = bridge.tabs.by_left(tab).copied();
            let fresh = prev != Some(engine_tab);
            bridge.tabs.insert(tab.clone(), engine_tab);
            if fresh {
                bridge.chromium_groups.sessions.remove_left(tab);
            }
            let container = if fresh {
                listed.and_then(|listed| listed.container_id.clone())
            } else if let Some(existing) = bridge.tab_bindings.get(tab) {
                existing.container.clone()
            } else {
                listed.and_then(|listed| listed.container_id.clone())
            };
            let bound_profile = profile.map(|profile| (profile, bridge.profiles.epoch(profile)));
            bridge.tab_bindings.insert(
                tab.clone(),
                crate::coordinator::TabBinding {
                    window: window.clone(),
                    profile: bound_profile,
                    container,
                },
            );
            let page = &mut bridge.runtime_mut(tab).engine;
            page.pending_restore = None;
            if fresh {
                page.new_tab = false;
            }
            let replaced = prev.is_some() && fresh;
            let woke = fresh
                && resuming
                && native
                    .as_ref()
                    .is_some_and(|info| !info.closed && !info.discarded);
            let applied = page.applied.get_or_insert_default();
            if fresh {
                *applied = Applied::for_fresh_page(state.settings.page_zoom(), *applied);
            }
            if woke {
                applied.asleep = false;
            }
            let confirmed_open = native
                .as_ref()
                .is_some_and(|info| info.tab_id > 0 && !info.closed);
            if confirmed_open
                && let Some(listed) = listed
                && profile.is_some()
                && bridge.profiles.engine_of(&listed.profile_id) == profile
                && state
                    .window(listed.window_id.as_str())
                    .is_some_and(|w| shown_tabs(&state, w).contains(tab))
            {
                bridge.stale_profile_recoveries.remove(&listed.profile_id);
            }
            if replaced || woke {
                bridge.media.waiting_for_wake.remove(tab);
            }
            if fresh
                && resuming
                && native
                    .as_ref()
                    .is_some_and(|info| info.discarded && !info.closed)
            {
                bridge.media.waiting_for_wake.insert(tab.clone());
            }
            (replaced, woke)
        };
        if replaced {
            self.end_upload_arms_for_unbound_tab(tab);
            self.clear_page_media(tab);
            self.drop_page_requests(tab, false);
        }
        if let Some(engine) = engine.as_ref()
            && self.backend() == EngineBackend::Mac
        {
            let color = contents_background(&state, window, self.system_dark());
            let applied = apply_contents_background(engine.as_ref(), engine_tab, color);
            if let Some(settings) = self
                .bridge
                .lock()
                .tab_runtime
                .get_mut(tab)
                .and_then(|runtime| runtime.engine.applied.as_mut())
            {
                settings.contents_background = applied.then_some(color);
            }
            if applied {
                ardia_telemetry::counts::count("tab_loading_backdrops_applied");
            }
        }
        if let Some(info) = native.as_ref() {
            self.note_group_tab(tab, info);
        }
        self.replay_asks_held_for(engine_tab);
        self.note_tab_had_page(tab);
        self.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                engine_tab_id: Some(Some(engine_tab.to_string())),
                discarded: woke.then_some(false).or(page.discarded),
                ..page
            },
        });
        if let Some(engine) = engine {
            let _ = engine.tab_command(engine_tab, TabCommand::DeliverHeldPageMessages);
        }
        self.flush_deferred_reload(tab, engine_tab, true);
        self.mark_dirty();
    }

    pub(crate) fn flush_deferred_reload(
        &self,
        tab: &TabId,
        engine_tab: EngineTabId,
        defer_if_opening: bool,
    ) {
        let Some(reload) = self.bridge.lock().runtime(tab).reload_on_bind else {
            return;
        };
        let Some(engine) = self.engine() else {
            return;
        };
        if self.engine_tab(tab) != Some(engine_tab) {
            return;
        }
        if reload == crate::coordinator::ReloadOnBind::Soft {
            if !defer_if_opening
                || engine
                    .tab_info(engine_tab)
                    .is_ok_and(|info| info.tab_id > 0 && !info.closed)
            {
                self.reload_accepted(tab);
            }
            return;
        }
        match engine.reload_ignoring_cache(engine_tab) {
            Ok(()) => self.reload_accepted(tab),
            Err(EngineError::Failed(message))
                if defer_if_opening && message.contains("still opening") => {}
            Err(problem) if problem.is_gone() => {}
            Err(problem) => {
                self.bridge.lock().cancel_reload(tab);
                log::warn!("{tab} couldn't hard reload after materializing: {problem}");
            }
        }
    }

    pub(crate) fn unbind_tab(&self, tab: &TabId) {
        crate::scroll_zoom::forget_tab(tab);
        let closed = self.store().snapshot().tab(tab.as_str()).is_none();
        let (engine_tab, share_idle) = {
            let mut bridge = self.bridge.lock();
            let engine_tab = bridge.tabs.remove_left(tab);
            bridge.chromium_groups.sessions.remove_left(tab);
            bridge.tab_bindings.remove(tab);
            if let Some(runtime) = bridge.tab_runtime.get_mut(tab) {
                runtime.engine = Default::default();
            }
            bridge.focused_link_frames.remove(tab);
            bridge.media.waiting_for_wake.remove(tab);
            bridge.clear_tab_icon(tab);
            bridge.readers.remove(tab);
            for shown in bridge.shown.values_mut() {
                shown.retain(|known| known != tab);
            }
            if let Some(engine_tab) = engine_tab {
                bridge.resize_acks.forget(engine_tab);
                bridge
                    .engine_active
                    .retain(|_, active| *active != engine_tab);
                bridge
                    .deferred_activate
                    .retain(|_, (_, active, _, _)| *active != engine_tab);
                bridge.placed_slots.retain(|_, slots| {
                    slots.remove(&engine_tab);
                    !slots.is_empty()
                });
            }
            bridge.tab_switches.retain(|_, open| open.tab != *tab);
            let mut share_idle = false;
            if closed {
                bridge.lifecycle.forget_tab(tab);
                share_idle = bridge.share.forget_tab(tab);
            }
            (engine_tab, share_idle)
        };
        if share_idle {
            crate::screen_capture::clear_thumbs();
        }
        if closed {
            self.publish_tab_uses();
        }
        self.clear_recorded_visit(tab);
        if engine_tab.is_some() {
            self.clear_page_media(tab);
            self.drop_page_requests(tab, false);
        }
        self.end_captures_of_tab(tab);
        if let Some(engine_tab) = engine_tab {
            self.cancel_scroll_for_engine_tab(engine_tab);
            self.drop_tab_held_prompts(engine_tab);
            self.forget_page_views(engine_tab);
        }
        if engine_tab.is_some() {
            self.end_upload_arms_for_unbound_tab(tab);
        }
        if engine_tab.is_some()
            && let Some(listed) = self.store().snapshot().tab(tab.as_str())
        {
            self.dispatch_quietly(Action::UpdatePage {
                tab: tab.clone(),
                update: PageUpdate {
                    engine_tab_id: Some(None),
                    loading: Some(false),
                    new_tab_home: (listed.live.new_tab_home
                        == Some(ardia_state::new_tab_home::NewTabHome::Opening))
                    .then_some(Some(ardia_state::new_tab_home::NewTabHome::Opening)),
                    ..PageUpdate::default()
                },
            });
        }
    }

    pub(crate) fn duplicate_in_engine(&self, source: &TabId, copy: &TabId) {
        let state = self.store().snapshot();
        let Some(listed) = state.tab(copy.as_str()) else {
            return;
        };
        let source =
            ardia_state::pin_share::holder_of_page(state.tab(source.as_str()).map(|t| &**t))
                .unwrap_or(source);
        if self.page_engine_of(&state, copy) == PageEngine::Webkit {
            if !listed.is_incognito() {
                crate::webkit::page::copy_history(
                    copy,
                    source,
                    &state.engine_profile(&listed.profile_id),
                );
            }
            return;
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let live = ardia_state::pin_share::live_page_of(&state, source);
        let (Some(source_tab), Some(engine_window), Some(profile)) = (
            self.engine_tab(&live),
            self.engine_window(&listed.window_id),
            self.engine_profile(&listed.profile_id),
        ) else {
            return;
        };
        match engine.duplicate_tab(
            engine_window,
            source_tab,
            profile,
            false,
            listed.container_id.as_ref().map(|id| id.as_str()),
        ) {
            Ok(Some(engine_tab)) => {
                self.bind_tab_in(copy, engine_tab, &listed.window_id, Some(profile));
                self.bridge.lock().runtime_mut(copy).page_origin =
                    crate::coordinator::PageOrigin::EngineCopy;
            }
            Ok(None) => log::debug!("the engine didn't copy {source}'s history"),
            Err(problem) => log::warn!("{source} couldn't be copied: {problem}"),
        }
    }

    fn apply_tab_settings(&self, state: &BrowserState, engine: &Arc<dyn BrowserEngine>) {
        let mapped: Vec<(TabId, EngineTabId, Applied)> = {
            let bridge = self.bridge.lock();
            bridge
                .tabs
                .iter()
                .map(|(tab, engine_tab)| {
                    (
                        tab.clone(),
                        *engine_tab,
                        bridge.runtime(tab).engine.applied.unwrap_or_default(),
                    )
                })
                .collect()
        };
        let shown: HashSet<TabId> = self
            .bridge
            .lock()
            .shown
            .values()
            .flatten()
            .cloned()
            .collect();
        let system_dark = self.system_dark();
        let mut backgrounds = HashMap::new();
        for (tab, engine_tab, applied) in mapped {
            let Some(listed) = state.tab(tab.as_str()) else {
                continue;
            };
            let mut next = applied;
            if self.backend() == EngineBackend::Mac {
                let color = *backgrounds
                    .entry(&listed.window_id)
                    .or_insert_with(|| contents_background(state, &listed.window_id, system_dark));
                if applied.contents_background != Some(color)
                    && apply_contents_background(engine.as_ref(), engine_tab, color)
                {
                    next.contents_background = Some(color);
                }
            }
            if let Some(muted) = applied
                .muted
                .to_send(ardia_state::mute::silenced(state, listed))
                && engine.set_muted(engine_tab, muted).is_ok()
            {
                next.muted.sent(muted);
            }
            if let Some(zoom) = ardia_state::zoom::to_send(listed.zoom, applied.zoom)
                && engine.set_zoom(engine_tab, zoom).is_ok()
            {
                next.zoom = zoom;
            }
            let pinned = listed.is_pinned();
            if pinned != applied.pinned
                && let Some(engine_window) = self.engine_window(&listed.window_id)
            {
                let index = state
                    .profile_index(&listed.window_id, &listed.profile_id, &tab)
                    .unwrap_or(0);
                if engine
                    .place_tab(engine_window, engine_tab, index as i32, pinned)
                    .is_ok()
                {
                    next.pinned = pinned;
                }
            }
            let asleep = matches!(listed.page.kind, PageKind::Asleep | PageKind::Frozen { .. })
                && !shown.contains(&tab);
            let mut stays_asleep = asleep;
            if asleep && !applied.asleep {
                if listed.page.kind == PageKind::Asleep {
                    stays_asleep = self.sleep_when_asked(listed, engine_tab, engine);
                } else if engine.discard(engine_tab).unwrap_or(false) {
                    self.suspend_media_for_discard(&tab);
                }
            }
            next.asleep = stays_asleep;
            if next != applied {
                self.bridge.lock().runtime_mut(&tab).engine.applied = Some(next);
            }
        }
    }
}

impl AppCoordinator {
    pub(crate) fn engine_close_ends_window(&self, state: &BrowserState, window: &WindowId) -> bool {
        self.bridge.lock().engine_made.contains(window)
            || state
                .window(window.as_str())
                .is_some_and(|w| w.kind == WindowKind::LittleArdia)
    }

    pub(crate) fn forget_closed_window(&self, window: &WindowId) {
        self.note_swipe_list_of(
            window,
            ardia_ui::window::swipe_overlay::SwipeList::Abandoned,
        );
        crate::popup_host::forget_window(self, window);
        self.end_capture_in(window);
        crate::little_handoff::closed(window);
        self.close_popup(window);
        self.shut_side_panel(window);
        let mut bridge = self.bridge.lock();
        bridge.app_windows.remove(window);
        bridge.engine_made.remove(window);
        bridge.toolbar_snapshots.remove(window);
        bridge.snapshots_pending.remove(window);
        bridge.pin_dialogs.remove(window);
        bridge.pages_to_refocus.remove(window);
        bridge.profile_switch_refocus.remove(window);
    }
}

impl crate::coordinator::Bridge {
    pub(crate) fn tab_home(&self, tab: &TabId) -> Option<&WindowId> {
        self.tab_bindings.get(tab).map(|binding| &binding.window)
    }

    pub(crate) fn tab_profile(&self, tab: &TabId) -> Option<EngineProfileId> {
        self.tab_bindings
            .get(tab)
            .and_then(crate::coordinator::TabBinding::engine_profile)
    }

    pub(crate) fn tab_engine_profile(&self, tab: &TabId) -> Option<(EngineProfileId, Option<u64>)> {
        self.tab_bindings
            .get(tab)
            .and_then(|binding| binding.profile)
    }

    pub(crate) fn set_tab_home(&mut self, tab: TabId, window: WindowId) {
        if let Some(binding) = self.tab_bindings.get_mut(&tab) {
            binding.window = window;
        } else {
            self.tab_bindings.insert(
                tab,
                crate::coordinator::TabBinding {
                    window,
                    profile: None,
                    container: None,
                },
            );
        }
    }

    pub(crate) fn tabs_in_window(&self, window: &WindowId) -> Vec<TabId> {
        self.tab_bindings
            .iter()
            .filter(|(_, binding)| &binding.window == window)
            .map(|(tab, _)| tab.clone())
            .collect()
    }

    pub(crate) fn tab_icon_theme(&self, tab: &TabId) -> Option<ardia_theme::IconTheme> {
        self.tab_icons.get(tab).and_then(|icon| icon.theme)
    }

    pub(crate) fn set_tab_icon_theme(
        &mut self,
        tab: &TabId,
        theme: Option<ardia_theme::IconTheme>,
    ) {
        match theme {
            Some(theme) => {
                self.tab_icons.entry(tab.clone()).or_default().theme = Some(theme);
            }
            None => {
                if let Some(icon) = self.tab_icons.get_mut(tab) {
                    icon.theme = None;
                    if icon.url.is_none() && icon.page.is_none() {
                        self.tab_icons.remove(tab);
                    }
                }
            }
        }
    }

    pub(crate) fn clear_tab_icon(&mut self, tab: &TabId) {
        self.tab_icons.remove(tab);
    }

    fn bind_loaded_profile(&mut self, profile: &ProfileId, id: EngineProfileId) {
        if self.profiles.engine_of(profile) != Some(id)
            && self.profile_paths.remove(profile).is_some()
        {
            self.media.autoplay.clear();
        }
        self.profiles.insert(profile.clone(), id);
    }

    pub(crate) fn profile_generation(&self, profile: &ProfileId) -> u64 {
        self.profile_generations.get(profile).copied().unwrap_or(0)
    }

    pub(crate) fn bump_profile_generation(&mut self, profile: &ProfileId) -> u64 {
        self.media.autoplay.clear();
        self.forget_page_icons(profile);
        let next = self.profile_generation(profile).wrapping_add(1);
        self.profile_generations.insert(profile.clone(), next);
        next
    }

    fn forget_profile_restores(&mut self, state: &BrowserState, profile: &ProfileId) {
        for (tab, runtime) in &mut self.tab_runtime {
            if runtime.engine.pending_restore.is_some()
                && state
                    .tab(tab.as_str())
                    .is_some_and(|listed| &listed.profile_id == profile)
            {
                runtime.engine.pending_restore = None;
            }
        }
    }

    fn forget_closed_tabs(&mut self, state: &BrowserState) {
        self.tab_runtime.retain(|tab, runtime| {
            let Some(listed) = state.tab(tab.as_str()) else {
                self.link_peek_count -= usize::from(runtime.has_link_peek());
                return false;
            };
            if listed.page.is_asleep() {
                runtime.engine.pending_restore = None;
            }
            true
        });
        let open = |tab: &TabId| state.tab(tab.as_str()).is_some();
        self.tab_icons.retain(|tab, _| open(tab));
        self.focused_link_frames.retain(|tab, _| open(tab));
        self.site.keep_tabs(open);
        self.prompts.keep_popup_tabs(open);
        self.typed_redirects.keep_tabs(open);
        self.tab_pictures.retain_open(&open);
        self.new_tab_pages.keep_tabs(open);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProfileStatus {
    Live,
    Gone,
    Indeterminate,
}

pub(crate) fn profile_info_status(
    result: &ardia_engine::EngineResult<ardia_engine::ProfileInfo>,
) -> ProfileStatus {
    match result {
        Ok(info) if !info.destroyed => ProfileStatus::Live,
        Ok(_) => ProfileStatus::Gone,
        Err(problem) if problem.is_gone() => ProfileStatus::Gone,
        Err(_) => ProfileStatus::Indeterminate,
    }
}

pub(crate) fn engine_profile_status(
    engine: &dyn BrowserEngine,
    id: EngineProfileId,
) -> ProfileStatus {
    profile_info_status(&engine.profile_info(id))
}

pub(crate) fn engine_profile_gone(engine: &dyn BrowserEngine, id: EngineProfileId) -> bool {
    engine_profile_status(engine, id) == ProfileStatus::Gone
}

pub(crate) fn canonical_profile_folder(state: &BrowserState, profile: &ProfileId) -> String {
    chromium_profile_folder(&state.engine_profile(profile))
}

fn changed_profile(
    state: &BrowserState,
    profiles: &crate::maps::ProfileMap,
    profile_keys: &HashMap<ProfileId, String>,
    tab: &TabId,
    bound: Option<EngineProfileId>,
) -> bool {
    bound.is_some_and(|bound| {
        state.tab(tab.as_str()).is_some_and(|listed| {
            if let Some(target) = profiles.engine_of(&listed.profile_id) {
                target != bound
            } else {
                let wanted = canonical_profile_folder(state, &listed.profile_id);
                !profile_keys.iter().any(|(other, key)| {
                    !other.is_incognito()
                        && chromium_profile_folder(key) == wanted
                        && profiles.engine_of(other) == Some(bound)
                })
            }
        })
    })
}

pub fn chromium_profile_folder(engine_profile: &str) -> String {
    if engine_profile.is_empty() {
        "Default".to_owned()
    } else if engine_profile == "Default" || engine_profile.starts_with("Profile ") {
        engine_profile.to_owned()
    } else {
        format!("Profile {engine_profile}")
    }
}

#[cfg(test)]
mod little_frame_tests {
    use super::*;
    use crate::control_scope::ControlScope;
    use ardia_engine::mock::MockCall;
    use ardia_state::settings::SettingsPatch;

    fn pump_settled(app: &AppCoordinator) {
        for _ in 0..12 {
            if app.pump().rounds == 0 {
                break;
            }
        }
    }

    fn coordinator_with_mock() -> (Arc<AppCoordinator>, Arc<ardia_engine::MockBrowserEngine>) {
        coordinator_with_backend(EngineBackend::Mock)
    }

    fn coordinator_with_backend(
        backend: EngineBackend,
    ) -> (Arc<AppCoordinator>, Arc<ardia_engine::MockBrowserEngine>) {
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("reconcile"),
        ));
        let engine = Arc::new(ardia_engine::MockBrowserEngine::started().reporting(backend));
        let app = AppCoordinator::new(
            store,
            engine.clone(),
            crate::coordinator::CoordinatorConfig {
                scratch: true,
                ..Default::default()
            },
        );
        app.set_waker(|| {});
        app.start();
        pump_settled(&app);
        (app, engine)
    }

    fn create_profile(app: &AppCoordinator, name: &str) -> ProfileId {
        app.dispatch_action(Action::CreateProfile {
            name: name.into(),
            color: None,
            icon: None,
        })
        .unwrap()
        .profile
        .unwrap()
    }

    fn switch_profile(app: &AppCoordinator, window: &WindowId, profile: &ProfileId) {
        app.dispatch_action(Action::SwitchProfile {
            window: window.clone(),
            profile: profile.clone(),
        })
        .unwrap();
        pump_settled(app);
    }

    fn share_profile(app: &AppCoordinator, profile: &ProfileId, with: &ProfileId) {
        app.dispatch_action(Action::ShareProfileData {
            profile: profile.clone(),
            with: with.clone(),
        })
        .unwrap();
    }

    fn new_tab(
        app: &AppCoordinator,
        window: &WindowId,
        url: &str,
        profile: Option<ProfileId>,
    ) -> TabId {
        app.dispatch_action(Action::NewTab {
            window: window.clone(),
            tab: ardia_state::actions::NewTab {
                url: Some(url.into()),
                profile,
                ..Default::default()
            },
        })
        .unwrap()
        .tab
        .unwrap()
    }

    fn has_service_since(
        engine: &ardia_engine::MockBrowserEngine,
        since: usize,
        expected: &str,
    ) -> bool {
        engine.calls()[since..]
            .iter()
            .any(|call| matches!(call, MockCall::Service { name, .. } if name == expected))
    }

    #[test]
    fn a_page_moving_into_a_busy_browser_waits_without_spinning_the_pump() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, engine) = coordinator_with_backend(EngineBackend::Mac);
        let settle = |app: &AppCoordinator| {
            for _ in 0..12 {
                if app.pump().rounds == 0 && app.poll_parked() == 0 {
                    break;
                }
            }
        };
        let frame = Rect::new(240.0, 45.0, 700.0, 560.0);
        let window = app.store().snapshot().window_order[0].clone();
        app.attach_app_window(
            &window,
            ardia_engine::NativeWindowHandle(std::ptr::dangling_mut::<std::ffi::c_void>()),
            frame,
        );
        let tab = new_tab(&app, &window, "https://moving.test/", None);
        settle(&app);
        let page = app.engine_tab(&tab).expect("the tab has a page");
        let home = app
            .engine_window(&window)
            .expect("the window has a Browser");
        let other = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .expect("a second window");
        app.attach_app_window(
            &other,
            ardia_engine::NativeWindowHandle(0x80 as *mut std::ffi::c_void),
            frame,
        );
        settle(&app);
        let target = app
            .engine_window(&other)
            .expect("the second window has a Browser");
        let busy_pump = |app: &AppCoordinator| {
            let report = app.pump();
            assert!(
                !app.has_pending_work() && report.rounds < 4,
                "a busy Browser leaves the pump idle instead of spinning it: {report:?}"
            );
            assert!(app.bridge.lock().busy_adoption_retry);
        };

        let now = Arc::new(parking_lot::Mutex::new(Instant::now()));
        let reading = now.clone();
        app.set_clock(move || *reading.lock());
        let pass_retry = |app: &AppCoordinator| {
            *now.lock() += BUSY_ADOPTION_RETRY;
            app.clock().moved();
            app.poll_parked();
            settle(app);
        };

        engine.force_adoption(page, Some(Adoption::Busy));
        app.dispatch_action(Action::MoveTab {
            tab: tab.clone(),
            window: other,
            index: 0,
        })
        .unwrap();
        busy_pump(&app);
        assert!(!engine.window_tabs(target).contains(&page));
        engine.force_adoption(page, None);
        engine.emit(EngineEvent::WindowCanTakeTabs { window: target });
        settle(&app);
        assert!(engine.window_tabs(target).contains(&page));
        assert_eq!(
            app.engine_tab(&tab),
            Some(page),
            "the page moves once the Browser can take it, without reloading"
        );
        pass_retry(&app);
        assert!(!app.bridge.lock().busy_adoption_retry);

        engine.force_adoption(page, Some(Adoption::Busy));
        app.dispatch_action(Action::MoveTab {
            tab: tab.clone(),
            window: window.clone(),
            index: 0,
        })
        .unwrap();
        busy_pump(&app);
        engine.force_adoption(page, None);
        settle(&app);
        assert!(
            !engine.window_tabs(home).contains(&page),
            "nothing retries before the retry is due"
        );
        pass_retry(&app);
        assert!(
            engine.window_tabs(home).contains(&page),
            "the retry timer finishes the move when no readiness event comes"
        );
        assert_eq!(app.engine_tab(&tab), Some(page));

        let stray = app.engine_tab(&tab).expect("the tab has a page");
        engine.force_adoption(stray, Some(Adoption::Busy));
        app.bridge.lock().strays.insert(window.clone(), stray);
        app.mark_dirty();
        busy_pump(&app);
        assert_eq!(app.bridge.lock().strays.get(&window), Some(&stray));
        engine.force_adoption(stray, None);
        engine.emit(EngineEvent::WindowCanTakeTabs { window: home });
        settle(&app);
        assert_eq!(
            app.bridge.lock().strays.get(&window),
            None,
            "a stray waiting on a busy Browser is taken in once it can be"
        );
    }

    #[test]
    fn a_tab_an_extension_inserts_on_the_mac_stays_in_its_window_and_drops_its_views_when_moved() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, engine) = coordinator_with_backend(EngineBackend::Mac);
        let settle = |app: &AppCoordinator| {
            for _ in 0..12 {
                if app.pump().rounds == 0 && app.poll_parked() == 0 {
                    break;
                }
            }
        };
        let window = app.store().snapshot().window_order[0].clone();
        let frame = Rect::new(240.0, 45.0, 700.0, 560.0);
        app.attach_app_window(
            &window,
            ardia_engine::NativeWindowHandle(std::ptr::dangling_mut::<std::ffi::c_void>()),
            frame,
        );
        let opener = new_tab(&app, &window, "https://extension-opener.test/", None);
        settle(&app);
        let engine_window = app
            .engine_window(&window)
            .expect("the window has a Browser");
        let profile = app
            .engine_tab(&opener)
            .and_then(|bound| engine.tab_info(bound).ok())
            .and_then(|info| info.profile)
            .expect("the window's tabs have a Chromium profile");
        let inserted = engine
            .simulate_extension_tab(engine_window, profile, "https://extension.test/")
            .expect("Chromium inserts the tab chrome.tabs.create made");
        settle(&app);
        let tab = app.state_tab(inserted).expect("the inserted tab is listed");
        let chromium_id = |engine: &ardia_engine::MockBrowserEngine| {
            engine.tab_info(inserted).map(|info| info.tab_id).ok()
        };
        let extension_id = chromium_id(&engine).expect("Chromium gave the tab an id");
        let listed_in = |app: &AppCoordinator| {
            app.store()
                .snapshot()
                .tab(tab.as_str())
                .map(|t| t.window_id.clone())
        };
        assert_eq!(listed_in(&app), Some(window.clone()));
        engine
            .tab_command(inserted, ardia_engine::TabCommand::ShowDevTools)
            .expect("DevTools opens");
        settle(&app);
        assert!(app.devtools_open(&tab));
        let views = app.tab_views(&tab).expect("the inserted tab has views");
        assert!(views.page_view.is_some() && views.devtools_view.is_some());
        let cached = |app: &AppCoordinator| {
            let side = app.side().expect("the main thread side").borrow();
            (
                side.views.contains_key(&inserted),
                side.devtools.contains_key(&inserted),
            )
        };
        for _ in 0..3 {
            settle(&app);
        }
        assert!(
            engine.window_tabs(engine_window).contains(&inserted),
            "the inserted tab stays in the Browser Chromium put it in"
        );
        assert_eq!(app.engine_tab(&tab), Some(inserted));
        assert_eq!(listed_in(&app), Some(window));
        assert_eq!(
            cached(&app),
            (true, true),
            "a tab that stays keeps its cached page and DevTools views"
        );

        let other = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .expect("a second window");
        app.attach_app_window(
            &other,
            ardia_engine::NativeWindowHandle(0x80 as *mut std::ffi::c_void),
            frame,
        );
        settle(&app);
        let other_engine = app
            .engine_window(&other)
            .expect("the second window has a Browser");
        app.dispatch_action(Action::MoveTab {
            tab: tab.clone(),
            window: other.clone(),
            index: 0,
        })
        .unwrap();
        settle(&app);
        assert_eq!(listed_in(&app), Some(other));
        assert!(engine.window_tabs(other_engine).contains(&inserted));
        assert!(!engine.window_tabs(engine_window).contains(&inserted));
        assert_eq!(
            app.engine_tab(&tab),
            Some(inserted),
            "a moved tab keeps the id the extension holds"
        );
        assert_eq!(chromium_id(&engine), Some(extension_id));
        assert_eq!(
            cached(&app),
            (false, false),
            "a tab moved to another window drops its cached page and DevTools views"
        );
    }

    #[test]
    fn little_ardia_frame_and_chromium_loading_color_updates() {
        let frame = little_ardia_frame([900.0, 640.0]);
        assert_eq!((frame.width, frame.height), (900.0, 640.0));
        let broken = little_ardia_frame([f64::NAN, -4.0]);
        assert_eq!((broken.width, broken.height), (900.0, 640.0));

        let (app, engine) = coordinator_with_backend(EngineBackend::Mac);
        let window = app.store().snapshot().window_order[0].clone();
        let set_appearance = |appearance| {
            app.dispatch_action(Action::UpdateSettings {
                patch: SettingsPatch::new().set("appearance", appearance),
                from_sync: false,
            })
            .unwrap();
            app.pump();
        };
        set_appearance("light");
        let tab = new_tab(&app, &window, "https://page.example/", None);
        app.pump();
        let bound = app.engine_tab(&tab).expect("tab bound");
        let colors = || {
            engine
                .calls()
                .into_iter()
                .filter_map(|call| match call {
                    MockCall::Tab(id, TabCommand::SetContentsBackgroundColor { color })
                        if id == bound =>
                    {
                        color
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let light = colors();
        assert_eq!(light.len(), 1);
        set_appearance("dark");
        let dark = colors();
        assert_eq!(dark.len(), 2);
        assert_eq!(app.engine_tab(&tab), Some(bound));
        assert!(dark[1].r < light[0].r);
        app.reconcile();
        assert_eq!(colors(), dark);
    }

    struct SwitchWorld {
        app: Arc<AppCoordinator>,
        engine: Arc<ardia_engine::MockBrowserEngine>,
        window: WindowId,
        engine_window: EngineWindowId,
        tabs: [(TabId, EngineTabId); 3],
    }

    impl SwitchWorld {
        fn new() -> SwitchWorld {
            let (app, engine) = coordinator_with_mock();
            let window = app.store().snapshot().window_order[0].clone();
            let first = app
                .store()
                .snapshot()
                .window(window.as_str())
                .and_then(|browser| browser.active_tab())
                .cloned()
                .expect("starting tab");
            let mut opened = vec![first];
            for url in ["https://second.example/", "https://third.example/"] {
                let tab = new_tab(&app, &window, url, None);
                app.pump();
                opened.push(tab);
            }
            let engine_window = app.engine_window(&window).expect("bound window");
            let bound = |tab: &TabId| (tab.clone(), app.engine_tab(tab).expect("bound tab"));
            let tabs = [bound(&opened[0]), bound(&opened[1]), bound(&opened[2])];
            SwitchWorld {
                app,
                engine,
                window,
                engine_window,
                tabs,
            }
        }

        fn select(&self, which: usize) {
            self.app
                .store()
                .dispatch(Action::ActivateTab {
                    tab: self.tabs[which].0.clone(),
                })
                .unwrap();
        }

        fn select_restoring_tab(&self) {
            let restoring = self
                .app
                .store()
                .dispatch(Action::NewTab {
                    window: self.window.clone(),
                    tab: ardia_state::actions::NewTab {
                        url: Some("https://restoring.example/".into()),
                        ..Default::default()
                    },
                })
                .unwrap()
                .tab
                .unwrap();
            self.app.begin_restore(&restoring);
            self.app.reconcile();
            assert_eq!(self.app.engine_tab(&restoring), None);
            assert_eq!(self.app.active_tab(), Some(restoring));
        }

        fn defer(&self, which: usize) -> Option<u64> {
            let (tab, engine_tab) = &self.tabs[which];
            self.app
                .defer_tab_switch(&self.window, self.engine_window, *engine_tab, tab)
        }

        fn ticket(&self, which: usize) -> u64 {
            self.app
                .tab_switch_ticket_for(&self.window, &self.tabs[which].0)
        }

        fn release(&self, which: usize, ticket: u64) {
            self.app
                .release_tab_switch(&self.window, &self.tabs[which].0, ticket);
        }

        fn activations(&self, which: usize) -> usize {
            let shown = self.tabs[which].1;
            self.engine
                .calls()
                .into_iter()
                .filter(|call| {
                    matches!(
                        call,
                        MockCall::Window(id, ardia_engine::WindowCommand::ActivateTab { tab })
                            if *id == self.engine_window && *tab == shown
                    )
                })
                .count()
        }

        fn shown(&self) -> Option<EngineTabId> {
            self.app
                .bridge
                .lock()
                .engine_active
                .get(&self.window)
                .copied()
        }

        fn deferred(&self) -> Option<(TabId, u64)> {
            self.app
                .bridge
                .lock()
                .deferred_activate
                .get(&self.window)
                .map(|(_, _, tab, generation)| (tab.clone(), *generation))
        }

        fn open_ticket(&self) -> Option<crate::coordinator::TabSwitchTicket> {
            self.app
                .bridge
                .lock()
                .tab_switches
                .get(&self.window)
                .cloned()
        }

        fn echoes(&self) -> usize {
            self.app
                .bridge
                .lock()
                .strip_follow
                .pending_echoes(&self.window)
        }
    }

    #[test]
    fn a_shown_page_is_refocused_after_its_document_commits_or_its_deferred_switch_lands() {
        let world = SwitchWorld::new();
        let take = |world: &SwitchWorld| {
            ardia_ui::UiHost::take_pages_to_refocus(world.app.as_ref(), &world.window)
        };
        world.select(1);
        let ticket = world.defer(1).expect("deferred");
        world.app.reconcile();
        take(&world);
        world.release(1, ticket);
        assert_eq!(world.shown(), Some(world.tabs[1].1));
        assert_eq!(take(&world), vec![world.tabs[1].0.clone()]);
        assert!(take(&world).is_empty(), "a request is handed over once");

        world.engine.emit(EngineEvent::DocumentCommitted {
            tab: world.tabs[1].1,
        });
        world.app.pump();
        assert_eq!(take(&world), vec![world.tabs[1].0.clone()]);

        world.engine.emit(EngineEvent::DocumentCommitted {
            tab: world.tabs[0].1,
        });
        world.app.pump();
        assert!(
            take(&world).is_empty(),
            "a tab the window doesn't show never asks for focus"
        );
    }

    #[test]
    fn auto_pip_refocuses_only_the_selected_page_once_when_the_player_opens() {
        let _scope = ControlScope::isolated();
        for kind in [
            ardia_engine::PipKind::Video,
            ardia_engine::PipKind::Document,
        ] {
            let world = SwitchWorld::new();
            let take =
                || ardia_ui::UiHost::take_pages_to_refocus(world.app.as_ref(), &world.window);
            let pip = |source: usize, active| {
                world.engine.emit(EngineEvent::PipChanged {
                    tab: world.tabs[source].1,
                    state: ardia_engine::PipState {
                        active,
                        kind,
                        ..Default::default()
                    },
                });
                world.app.pump();
            };
            world.select(1);
            world.app.pump();
            take();
            pip(2, true);
            assert_eq!(take(), vec![world.tabs[1].0.clone()], "{kind:?}");
            pip(2, true);
            pip(2, false);
            pip(1, true);
            assert!(
                take().is_empty(),
                "updates, close and foreground entry leave focus alone"
            );
            let peek = world
                .app
                .dispatch_action(Action::OpenPeek {
                    window: world.window.clone(),
                    url: "https://peek.example/".into(),
                    source: Some(world.tabs[1].0.clone()),
                })
                .unwrap()
                .tab
                .unwrap();
            world.app.pump();
            world.app.reconcile();
            take();
            pip(2, true);
            assert_eq!(take(), vec![peek], "the Peek page owns the keyboard");
        }
    }

    #[test]
    fn tab_activated_in_another_profile_leaves_engine_active_on_the_shown_tab() {
        let world = SwitchWorld::new();
        let shown = world.tabs[2].clone();
        assert_eq!(world.shown(), Some(shown.1));
        let work = world
            .app
            .dispatch_action(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        let other = world
            .app
            .dispatch_action(Action::NewTab {
                window: world.window.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some("https://work.example/".into()),
                    profile: Some(work),
                    background: true,
                    ..ardia_state::actions::NewTab::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        world.app.pump();
        let other_engine = world
            .app
            .engine_tab(&other)
            .expect("bound other-profile tab");
        let default_profile = world
            .app
            .store()
            .snapshot()
            .window(world.window.as_str())
            .unwrap()
            .profile_id
            .clone();

        world.engine.take_calls();
        world.engine.emit(EngineEvent::TabActivated {
            window: world.engine_window,
            tab: other_engine,
        });
        world.app.pump();

        assert_eq!(
            world.shown(),
            Some(shown.1),
            "other-profile strip activation must not overwrite engine_active"
        );
        let reactivated = world.engine.take_calls().into_iter().any(|call| {
            matches!(
                call,
                MockCall::Window(_, ardia_engine::WindowCommand::ActivateTab { .. })
            )
        });
        assert!(
            !reactivated,
            "other-profile strip activation must not trigger a spurious engine activate_tab"
        );
        let state = world.app.store().snapshot();
        assert_eq!(
            state
                .active_tab(world.window.as_str())
                .map(|t| t.id.clone()),
            Some(shown.0)
        );
        assert_eq!(
            state.window(world.window.as_str()).unwrap().profile_id,
            default_profile
        );
    }

    #[test]
    fn tab_activated_in_a_profile_sharing_the_shown_strip_still_tracks_engine_active() {
        let world = SwitchWorld::new();
        let shown = world.tabs[2].clone();
        let default_profile = world
            .app
            .store()
            .snapshot()
            .window(world.window.as_str())
            .unwrap()
            .profile_id
            .clone();
        let side = world
            .app
            .dispatch_action(Action::CreateProfile {
                name: "Side".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        world
            .app
            .dispatch_action(Action::ShareProfileData {
                profile: side.clone(),
                with: default_profile.clone(),
            })
            .unwrap();
        let sibling = world
            .app
            .dispatch_action(Action::NewTab {
                window: world.window.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some("https://side.example/".into()),
                    profile: Some(side),
                    background: true,
                    ..ardia_state::actions::NewTab::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        world.app.pump();
        world.app.reconcile();
        let sibling_engine = world.app.engine_tab(&sibling).expect("bound sibling tab");
        assert_eq!(world.shown(), Some(shown.1));

        world.engine.take_calls();
        world.engine.emit(EngineEvent::TabActivated {
            window: world.engine_window,
            tab: sibling_engine,
        });
        world.app.pump();

        assert_eq!(
            world.activations(2),
            1,
            "a profile sharing the shown profile's data shares its Chromium strip, so the shown tab is put back"
        );
        assert_eq!(world.shown(), Some(shown.1));
        let state = world.app.store().snapshot();
        assert_eq!(
            state
                .active_tab(world.window.as_str())
                .map(|t| t.id.clone()),
            Some(shown.0)
        );
        assert_eq!(
            state.window(world.window.as_str()).unwrap().profile_id,
            default_profile
        );
    }

    #[test]
    fn tab_activated_on_a_peek_in_the_shown_profile_still_tracks_engine_active() {
        let world = SwitchWorld::new();
        let shown = world.tabs[2].clone();
        let peek = world
            .app
            .dispatch_action(Action::OpenPeek {
                window: world.window.clone(),
                url: "https://peek.example/".into(),
                source: Some(shown.0.clone()),
            })
            .unwrap()
            .tab
            .unwrap();
        world.app.pump();
        world.app.reconcile();
        let peek_engine = world.app.engine_tab(&peek).expect("bound peek tab");
        assert_eq!(world.shown(), Some(shown.1));

        world.engine.take_calls();
        world.engine.emit(EngineEvent::TabActivated {
            window: world.engine_window,
            tab: peek_engine,
        });
        world.app.pump();

        assert_eq!(
            world.activations(2),
            1,
            "a same-profile strip activation moves what the engine shows, so the shown tab is put back"
        );
        assert_eq!(world.shown(), Some(shown.1));
        assert_eq!(
            world
                .app
                .store()
                .snapshot()
                .active_tab(world.window.as_str())
                .map(|t| t.id.clone()),
            Some(shown.0)
        );
    }

    #[test]
    fn switching_profiles_queues_a_refocus_for_the_newly_activated_profiles_page() {
        let (app, _engine) = coordinator_with_backend(EngineBackend::Mac);
        let window = app.store().snapshot().window_order[0].clone();
        let home = app
            .store()
            .snapshot()
            .window(window.as_str())
            .expect("window")
            .profile_id
            .clone();
        pump_settled(&app);
        let pending = |app: &AppCoordinator| {
            app.bridge
                .lock()
                .profile_switch_refocus
                .get(&window)
                .cloned()
        };
        assert!(
            ardia_ui::UiHost::take_pages_to_refocus(app.as_ref(), &window).is_empty()
                && pending(&app).is_none(),
            "a window getting its first profile is not a profile switch"
        );
        let work = create_profile(&app, "Work");
        let home_tab = new_tab(&app, &window, "https://home.example/", Some(home.clone()));
        pump_settled(&app);
        switch_profile(&app, &window, &work);
        let work_tab = new_tab(&app, &window, "https://work.example/", Some(work.clone()));
        pump_settled(&app);
        assert_eq!(
            pending(&app),
            None,
            "showing the switched profile's page spends its refocus"
        );
        switch_profile(&app, &window, &home);
        let _ = ardia_ui::UiHost::take_pages_to_refocus(app.as_ref(), &window);

        switch_profile(&app, &window, &work);
        assert_eq!(
            ardia_ui::UiHost::take_pages_to_refocus(app.as_ref(), &window),
            vec![work_tab],
            "switching profiles queues an engine focus request for the new profile's active page"
        );
        assert!(
            ardia_ui::UiHost::take_pages_to_refocus(app.as_ref(), &window).is_empty(),
            "the queued refocus request is consumed once"
        );

        switch_profile(&app, &window, &home);
        assert_eq!(
            ardia_ui::UiHost::take_pages_to_refocus(app.as_ref(), &window),
            vec![home_tab],
            "switching back queues a refocus for the previous profile's active page"
        );
    }

    #[test]
    fn a_profile_switch_whose_page_wakes_later_refocuses_it_once_the_deferred_activation_lands() {
        let (app, _engine) = coordinator_with_backend(EngineBackend::Mac);
        let window = app.store().snapshot().window_order[0].clone();
        let home = app
            .store()
            .snapshot()
            .window(window.as_str())
            .expect("window")
            .profile_id
            .clone();
        let work = create_profile(&app, "Work");
        let home_tab = new_tab(&app, &window, "https://home.example/", Some(home.clone()));
        pump_settled(&app);
        switch_profile(&app, &window, &work);
        let work_tab = new_tab(&app, &window, "https://work.example/", Some(work.clone()));
        pump_settled(&app);
        switch_profile(&app, &window, &home);
        let take = |app: &AppCoordinator| ardia_ui::UiHost::take_pages_to_refocus(app, &window);
        let pending = |app: &AppCoordinator| {
            app.bridge
                .lock()
                .profile_switch_refocus
                .get(&window)
                .cloned()
        };
        let shown = |app: &AppCoordinator| app.bridge.lock().engine_active.get(&window).copied();
        let _ = take(&app);
        assert_eq!(shown(&app), app.engine_tab(&home_tab));
        MANUAL_TAB_SWITCHES.set(true);

        app.dispatch_action(Action::SwitchProfile {
            window: window.clone(),
            profile: work.clone(),
        })
        .unwrap();
        app.reconcile();
        let (waiting, ticket) = app
            .bridge
            .lock()
            .deferred_activate
            .get(&window)
            .map(|(_, _, tab, generation)| (tab.clone(), *generation))
            .expect("the switched profile's page waits to wake before it shows");
        assert_eq!(waiting, work_tab);
        assert_eq!(shown(&app), app.engine_tab(&home_tab));
        assert_eq!(
            pending(&app),
            Some((work, work_tab.clone())),
            "the switch keeps its refocus while its page waits to wake"
        );
        assert!(
            take(&app).is_empty(),
            "nothing asks for focus before the switched profile's page shows"
        );
        app.reconcile();
        assert!(take(&app).is_empty());

        app.release_tab_switch(&window, &work_tab, ticket);
        assert_eq!(shown(&app), app.engine_tab(&work_tab));
        assert_eq!(
            take(&app),
            vec![work_tab],
            "the deferred activation asks to refocus the switched profile's page"
        );
        assert_eq!(
            pending(&app),
            None,
            "the deferred activation spends the switch's refocus"
        );
        pump_settled(&app);
        app.reconcile();
        assert!(
            take(&app).is_empty(),
            "reconcile never asks again for a switch the deferred activation already refocused"
        );
    }

    #[test]
    fn a_switch_whose_page_never_shows_leaves_no_refocus_for_a_later_tab() {
        let (app, _engine) = coordinator_with_backend(EngineBackend::Mac);
        let window = app.store().snapshot().window_order[0].clone();
        let home = app
            .store()
            .snapshot()
            .window(window.as_str())
            .expect("window")
            .profile_id
            .clone();
        let work = create_profile(&app, "Work");
        new_tab(&app, &window, "https://home.example/", Some(home.clone()));
        pump_settled(&app);
        switch_profile(&app, &window, &work);
        let work_tab = new_tab(&app, &window, "https://work.example/", Some(work.clone()));
        pump_settled(&app);
        let restoring = app
            .store()
            .dispatch(Action::NewTab {
                window: window.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some("https://restoring.example/".into()),
                    ..Default::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        app.bridge
            .lock()
            .runtime_mut(&restoring)
            .engine
            .pending_restore = Some(1);
        app.store()
            .dispatch(Action::ActivateTab {
                tab: restoring.clone(),
            })
            .unwrap();
        app.reconcile();
        assert_eq!(app.engine_tab(&restoring), None);
        app.store()
            .dispatch(Action::SwitchProfile {
                window: window.clone(),
                profile: home,
            })
            .unwrap();
        app.reconcile();
        let take = |app: &AppCoordinator| ardia_ui::UiHost::take_pages_to_refocus(app, &window);
        let _ = take(&app);

        app.store()
            .dispatch(Action::SwitchProfile {
                window: window.clone(),
                profile: work.clone(),
            })
            .unwrap();
        app.reconcile();
        assert_eq!(
            app.bridge
                .lock()
                .profile_switch_refocus
                .get(&window)
                .cloned(),
            Some((work, restoring)),
            "the switch waits for the page it switched to"
        );
        assert!(take(&app).is_empty());

        app.store()
            .dispatch(Action::ActivateTab {
                tab: work_tab.clone(),
            })
            .unwrap();
        app.reconcile();
        let shown = app.bridge.lock().engine_active.get(&window).copied();
        assert_eq!(shown, app.engine_tab(&work_tab));
        assert!(
            take(&app).is_empty(),
            "a tab activated after the switch never spends the switch's refocus"
        );
        assert!(
            !app.bridge
                .lock()
                .profile_switch_refocus
                .contains_key(&window),
            "a refocus for a page that never showed is dropped once another page shows"
        );
    }

    #[test]
    fn refocus_requests_go_with_an_engine_closed_window_and_never_queue_for_little_ardia() {
        let world = SwitchWorld::new();
        world.engine.emit(EngineEvent::DocumentCommitted {
            tab: world.tabs[2].1,
        });
        world.app.pump();
        assert!(
            world
                .app
                .bridge
                .lock()
                .pages_to_refocus
                .contains_key(&world.window),
            "the shown page's commit is queued"
        );
        world.engine.emit(EngineEvent::WindowClosed {
            window: world.engine_window,
        });
        world.app.pump();
        assert!(
            !world
                .app
                .bridge
                .lock()
                .pages_to_refocus
                .contains_key(&world.window),
            "a window the engine closed leaves nothing queued"
        );

        let world = SwitchWorld::new();
        let little = world
            .app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::LittleArdia,
                profile: None,
                url: Some("https://little.test/".into()),
                frame: None,
            })
            .unwrap()
            .window
            .expect("Little Ardia");
        world.app.pump();
        let page = world
            .app
            .store()
            .snapshot()
            .window(little.as_str())
            .and_then(|window| window.active_tab())
            .cloned()
            .expect("Little Ardia's page");
        world
            .app
            .bridge
            .lock()
            .shown
            .insert(little.clone(), vec![page.clone()]);
        world.app.ask_to_refocus_page(&page);
        assert!(
            !world
                .app
                .bridge
                .lock()
                .pages_to_refocus
                .contains_key(&little),
            "Little Ardia never takes the queue, so nothing is left in it"
        );
    }

    #[test]
    fn a_refused_immediate_switch_reconciles_once_more_and_then_stops() {
        let _scope = ControlScope::isolated();
        let world = SwitchWorld::new();
        pump_settled(&world.app);
        let (tab, target) = world.tabs[1].clone();
        let shown = world.shown();
        let echoes = world.echoes();
        let before = world.app.reconcile_runs();
        world.engine.remove_tab_losing_its_events(target);
        world.app.post(move |app| {
            app.dispatch_action(Action::ActivateTab { tab }).unwrap();
        });
        world.app.pump();
        assert_eq!(world.app.active_tab(), Some(world.tabs[1].0.clone()));
        assert_eq!(world.shown(), shown);
        assert_eq!(world.app.reconcile_runs(), before + 2);
        assert_eq!(world.echoes(), echoes);
        assert!(!world.app.has_pending_work());
        assert_eq!(world.app.pump().rounds, 0);
    }

    #[test]
    fn a_refused_switch_gets_a_fresh_retry_after_visiting_a_restoring_tab() {
        let _scope = ControlScope::isolated();
        let world = SwitchWorld::new();
        pump_settled(&world.app);
        world.engine.remove_tab_losing_its_events(world.tabs[1].1);
        let visit = || {
            let before = world.app.reconcile_runs();
            world.select(1);
            world.app.pump();
            assert_eq!(world.app.reconcile_runs(), before + 2);
            assert!(!world.app.has_pending_work());
            let ticket = world.open_ticket().expect("refused activation");
            assert!(ticket.activation_retried);
            ticket.generation
        };
        let first = visit();
        world.select_restoring_tab();
        assert_eq!(world.open_ticket(), None);
        assert_ne!(visit(), first);
    }

    #[test]
    fn posted_tab_switches_retire_the_previous_visit_before_returning_to_the_same_tab() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = SwitchWorld::new();
        pump_settled(&world.app);
        world.select(1);
        let previous = world.defer(1).expect("the first visit waits for a frame");
        for index in [0, 1] {
            let tab = world.tabs[index].0.clone();
            world.app.post(move |app| {
                app.dispatch_action(Action::ActivateTab { tab }).unwrap();
            });
        }
        let before = world.app.reconcile_runs();
        let previous_mode = MANUAL_TAB_SWITCHES.replace(true);
        world.app.pump();
        MANUAL_TAB_SWITCHES.set(previous_mode);
        let (tab, current) = world.deferred().expect("the last visit waits for a frame");
        assert_eq!(tab, world.tabs[1].0);
        assert_ne!(current, previous);
        world.release(1, previous);
        assert_eq!(world.shown(), Some(world.tabs[2].1));
        world.release(1, current);
        assert_eq!(world.shown(), Some(world.tabs[1].1));
        world
            .app
            .post_deferred_activate(world.window.clone(), current);
        pump_settled(&world.app);
        assert_eq!(world.app.reconcile_runs(), before + 2);
    }

    #[test]
    fn deferred_tab_switch_tickets_releases_and_echoes() {
        let world = SwitchWorld::new();
        assert_eq!(world.shown(), Some(world.tabs[2].1));
        world.select(1);
        let older = world.defer(1).expect("deferred");
        world.select(0);
        let newer = world.ticket(0);
        assert!(newer != 0 && newer != older);
        let before = world.activations(1);
        world.release(0, newer);
        assert_eq!(world.activations(1), before);
        assert_eq!(
            world.open_ticket().map(|open| (open.tab, open.released)),
            Some((world.tabs[0].0.clone(), true))
        );
        assert_eq!(world.defer(0), None);
        world.app.reconcile();
        assert_eq!(world.shown(), Some(world.tabs[0].1));
        assert_eq!((world.deferred(), world.open_ticket()), (None, None));

        let world = SwitchWorld::new();
        world.select(1);
        let first_visit = world.ticket(1);
        world.select(0);
        let between = world.ticket(0);
        world.select(1);
        let second_visit = world.defer(1).expect("deferred");
        assert!(first_visit != second_visit && between != second_visit);
        let before = world.activations(1);
        world.release(1, first_visit);
        assert_eq!(world.activations(1), before);
        assert_eq!(
            world.deferred(),
            Some((world.tabs[1].0.clone(), second_visit))
        );
        world.release(1, second_visit);
        assert_eq!(world.activations(1), before + 1);
        assert_eq!((world.deferred(), world.open_ticket()), (None, None));
        assert_eq!(world.shown(), Some(world.tabs[1].1));

        let world = SwitchWorld::new();
        world.select(1);
        let ticket = world.defer(1).expect("deferred");
        world.engine.emit(EngineEvent::WindowClosed {
            window: world.engine_window,
        });
        world.app.pump();
        assert_eq!((world.open_ticket(), world.deferred()), (None, None));
        let before = world.activations(1);
        world.release(1, ticket);
        assert_eq!(world.activations(1), before);
        assert_eq!((world.open_ticket(), world.ticket(1)), (None, 0));

        let world = SwitchWorld::new();
        let quiet = world.echoes();
        world.select(1);
        let ticket = world.defer(1).expect("deferred");
        assert_eq!(world.echoes(), quiet);
        world.select(2);
        world.app.reconcile();
        assert_eq!((world.deferred(), world.echoes()), (None, quiet));
        world.select(1);
        let ticket = world.defer(1).filter(|n| *n != ticket).expect("deferred");
        world.release(1, ticket);
        assert_eq!(world.echoes(), quiet + 1);
    }

    #[test]
    fn deferred_tab_switch_timers_do_not_fire_after_abandonment_or_replacement() {
        let world = SwitchWorld::new();
        MANUAL_TAB_SWITCHES.set(true);
        assert_eq!(world.shown(), Some(world.tabs[2].1));
        world.select(1);
        world.app.reconcile();
        let (deferred_tab, first_visit) = world.deferred().expect("deferred");
        assert_eq!(deferred_tab, world.tabs[1].0);

        world.select_restoring_tab();
        assert_eq!((world.deferred(), world.open_ticket()), (None, None));

        world.select(1);
        let second_visit = world.ticket(1);
        assert_ne!(second_visit, first_visit);
        world.app.reconcile();
        assert_eq!(
            world.deferred(),
            Some((world.tabs[1].0.clone(), second_visit))
        );
        let before = world.activations(1);
        world
            .app
            .flush_deferred_activate(&world.window, Some(first_visit));
        assert_eq!(world.activations(1), before);
        world.release(1, second_visit);
        assert_eq!(world.activations(1), before + 1);
        assert_eq!(world.shown(), Some(world.tabs[1].1));

        let world = SwitchWorld::new();
        MANUAL_TAB_SWITCHES.set(true);
        world.select(1);
        world.app.reconcile();
        let (_, first_visit) = world.deferred().expect("deferred");
        world.select(0);
        assert_ne!(world.ticket(0), 0);
        world.select(1);
        let second_visit = world.ticket(1);
        assert_ne!(second_visit, first_visit);
        world.app.reconcile();
        assert_eq!(
            world.deferred(),
            Some((world.tabs[1].0.clone(), second_visit))
        );
        let before = world.activations(1);
        world
            .app
            .flush_deferred_activate(&world.window, Some(first_visit));
        assert_eq!(world.activations(1), before);
        let passes = world.app.reconcile_runs();
        world
            .app
            .post_deferred_activate(world.window.clone(), second_visit);
        pump_settled(&world.app);
        assert_eq!(world.activations(1), before + 1);
        assert_eq!(world.app.reconcile_runs(), passes);
    }

    #[test]
    fn shared_profile_binding_preloads_extensions_only_for_the_mac_menu() {
        let (app, engine) = coordinator_with_mock();
        let default = app.store().snapshot().profile_order[0].clone();
        let engine_profile = app.engine_profile(&default).expect("loaded default");
        let work = create_profile(&app, "Work");
        share_profile(&app, &work, &default);
        assert_eq!(app.engine_profile(&work), None);
        let calls_before = engine.calls().len();
        assert_eq!(app.resolve_profile(&work), Some(engine_profile));
        assert_eq!(
            has_service_since(&engine, calls_before, "ac_extensions_list"),
            ardia_platform::OsKind::current().is_mac()
        );
    }

    #[test]
    fn shared_profile_shortcuts_private_replies_download_settings_and_tab_binding() {
        use crate::plugins::v3::env::{CoordinatorV3Env, V3Env};

        let (shared, mock) = coordinator_with_mock();
        let loaded = shared.store().snapshot().profile_order[0].clone();
        let alias = create_profile(&shared, "Unloaded alias");
        share_profile(&shared, &alias, &loaded);
        let mut state = (*shared.store().snapshot()).clone();
        state.profile_order = vec![alias.clone(), loaded.clone()].into();
        let folder = canonical_profile_folder(&state, &loaded);
        shared.store().replace_settled(state);
        assert!(shared.engine_profile(&alias).is_none());
        let directory = shared.service_profile_dir(&loaded).unwrap();
        mock.set_service_handler("ac_extensions_list", |directory, _| {
            Ok(serde_json::json!({"directory": directory}))
        });
        let env = CoordinatorV3Env::new(Arc::downgrade(&shared));
        for expected in [
            Ok(serde_json::json!({"directory": directory})),
            Err("the extension's profile is no longer loaded".into()),
        ] {
            let (send, receive) = std::sync::mpsc::channel();
            env.engine_call(
                &folder,
                "ac_extensions_list",
                serde_json::json!({}),
                Box::new(move |reply| send.send(reply).unwrap()),
            );
            shared.pump();
            assert_eq!(
                receive
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap(),
                expected
            );
            shared.forget_profile_binding(&loaded);
            shared.forget_profile_binding(&alias);
        }

        let (app, engine) = coordinator_with_mock();
        let default = app.store().snapshot().profile_order[0].clone();
        let work = create_profile(&app, "Work");
        share_profile(&app, &work, &default);
        assert_eq!(app.engine_profile(&work), None);
        let calls_before = engine.calls().len();
        let _ = app.cached_download_settings(&work);
        pump_settled(&app);
        assert!(app.engine_profile(&work).is_some());
        assert!(has_service_since(
            &engine,
            calls_before,
            "ac_downloads_settings"
        ));

        let (app, _) = coordinator_with_mock();
        let window = app.store().snapshot().window_order[0].clone();
        let default = app.store().snapshot().profile_order[0].clone();
        let work = create_profile(&app, "Work");
        switch_profile(&app, &window, &work);
        let old_work_engine = app.engine_profile(&work).expect("work loaded");
        let old_folder = app.store().snapshot().engine_profile(&work);
        let private_work = ProfileId::incognito(&window, &work);
        let alloc_wait = |watch: bool| {
            let mut bridge = app.bridge.lock();
            bridge.next_profile_wait += 1;
            let id = bridge.next_profile_wait;
            if watch {
                bridge.extension_watched.insert(private_work.clone());
            }
            bridge.profile_waits.insert(private_work.clone(), id);
            id
        };
        let stale_wait_id = alloc_wait(true);
        share_profile(&app, &work, &default);
        pump_settled(&app);
        assert!(!app.bridge.lock().extension_watched.contains(&private_work));
        let newer_wait_id = alloc_wait(false);
        app.profile_ready(
            &private_work,
            stale_wait_id,
            ExpectedProfile::Private {
                original: work,
                original_engine: old_work_engine,
                expected_folder: old_folder,
            },
            Ok(EngineProfileId::from_raw(999).unwrap()),
        );
        assert_eq!(app.engine_profile(&private_work), None);
        assert_eq!(
            app.bridge.lock().profile_waits.get(&private_work),
            Some(&newer_wait_id)
        );

        let (app, engine) = coordinator_with_mock();
        engine.set_service_handler("ac_downloads_settings", |profile_dir, _| {
            let folder = if profile_dir.ends_with("Default") {
                "/tmp/personal-downloads"
            } else {
                "/tmp/work-downloads"
            };
            Ok(json!({ "folder": folder, "askWhereToSave": false, "managed": false }))
        });
        let window = app.store().snapshot().window_order[0].clone();
        let default = app.store().snapshot().profile_order[0].clone();
        let work = create_profile(&app, "Work");
        switch_profile(&app, &window, &work);
        let _ = app.cached_download_settings(&work);
        pump_settled(&app);
        assert_eq!(
            app.cached_download_settings(&work).map(|s| s.folder),
            Some("/tmp/work-downloads".to_owned())
        );
        share_profile(&app, &work, &default);
        pump_settled(&app);
        assert_eq!(app.cached_download_settings(&work), None);
        pump_settled(&app);
        assert_eq!(
            app.cached_download_settings(&work).map(|s| s.folder),
            Some("/tmp/personal-downloads".to_owned())
        );

        let (app, engine) = coordinator_with_mock();
        let window = app.store().snapshot().window_order[0].clone();
        let engine_window = app.engine_window(&window).expect("engine window");
        let default = app.store().snapshot().profile_order[0].clone();
        let default_engine = app.engine_profile(&default).expect("default loaded");
        let work = create_profile(&app, "Work");
        let work_sibling = create_profile(&app, "Work Sibling");
        share_profile(&app, &work_sibling, &work);
        switch_profile(&app, &window, &work);
        let old_work_engine = app.engine_profile(&work).expect("work loaded");
        assert_ne!(old_work_engine, default_engine);
        share_profile(&app, &work, &default);
        pump_settled(&app);
        assert_eq!(app.engine_profile(&work), Some(default_engine));
        let pre_share_engine_tab = engine
            .open_tab(
                engine_window,
                OpenTab {
                    url: "https://pending-link.example/".into(),
                    profile: old_work_engine,
                    foreground: false,
                    container: None,
                },
            )
            .expect("pre-share tab");
        assert_eq!(
            engine.tab_info(pre_share_engine_tab).unwrap().profile,
            Some(old_work_engine)
        );
        let link_tab = new_tab(&app, &window, "https://pending-link.example/", Some(work));
        app.bind_tab(&link_tab, pre_share_engine_tab, &window);
        assert_eq!(
            app.bridge.lock().tab_profile(&link_tab),
            Some(old_work_engine)
        );
        pump_settled(&app);
        let replacement = app.engine_tab(&link_tab).expect("reopened");
        assert_ne!(replacement, pre_share_engine_tab);
        assert_eq!(
            engine.tab_info(replacement).unwrap().profile,
            Some(default_engine)
        );
    }

    fn first_container_of(app: &AppCoordinator, profile: &ProfileId) -> ardia_state::ContainerId {
        app.store().snapshot().profiles[profile].containers[1]
            .id
            .clone()
    }

    fn engine_profile_of_tab(
        app: &AppCoordinator,
        engine: &ardia_engine::MockBrowserEngine,
        tab: &TabId,
    ) -> Option<EngineProfileId> {
        engine.tab_info(app.engine_tab(tab)?).ok()?.profile
    }

    #[test]
    fn a_container_tab_keeps_its_profile_and_requests_its_storage_partition() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, engine) = coordinator_with_mock();
        let window = app.store().snapshot().window_order[0].clone();
        let home = app.store().snapshot().profile_order[0].clone();
        let home_engine = app.engine_profile(&home).expect("home loaded");
        let container = first_container_of(&app, &home);
        let plain = new_tab(&app, &window, "https://plain.example/", None);
        pump_settled(&app);
        assert_eq!(
            engine_profile_of_tab(&app, &engine, &plain),
            Some(home_engine)
        );
        let walled = new_tab(&app, &window, "https://walled.example/", None);
        app.dispatch_action(Action::MoveTabToContainer {
            tab: walled.clone(),
            container: Some(container.clone()),
        })
        .unwrap();
        pump_settled(&app);
        let walled_engine =
            engine_profile_of_tab(&app, &engine, &walled).expect("container tab bound");
        assert_eq!(walled_engine, home_engine);
        assert!(engine.calls().contains(&MockCall::OpenContainerTab(
            home_engine,
            Some(container.to_string()),
        )));
        assert_eq!(
            engine_profile_of_tab(&app, &engine, &plain),
            Some(home_engine)
        );
    }

    #[test]
    fn moving_a_tab_out_of_its_container_recreates_it_in_the_profile_engine() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, engine) = coordinator_with_mock();
        let window = app.store().snapshot().window_order[0].clone();
        let home = app.store().snapshot().profile_order[0].clone();
        let home_engine = app.engine_profile(&home).expect("home loaded");
        let container = first_container_of(&app, &home);
        let tab = new_tab(&app, &window, "https://moving.example/", None);
        app.dispatch_action(Action::MoveTabToContainer {
            tab: tab.clone(),
            container: Some(container.clone()),
        })
        .unwrap();
        pump_settled(&app);
        assert_eq!(
            engine_profile_of_tab(&app, &engine, &tab),
            Some(home_engine)
        );
        assert!(engine.calls().contains(&MockCall::OpenContainerTab(
            home_engine,
            Some(container.to_string()),
        )));
        let walled_page = app.engine_tab(&tab).expect("container page");
        app.dispatch_action(Action::MoveTabToContainer {
            tab: tab.clone(),
            container: None,
        })
        .unwrap();
        pump_settled(&app);
        let plain_page = app.engine_tab(&tab).expect("default page");
        assert_ne!(
            plain_page, walled_page,
            "the page reopened outside the container"
        );
        assert!(
            engine.tab_info(walled_page).is_ok_and(|info| info.closed)
                || engine.tab_info(walled_page).is_err()
        );
        assert_eq!(
            engine_profile_of_tab(&app, &engine, &tab),
            Some(home_engine)
        );
    }

    #[test]
    fn deleting_a_container_removes_its_partition_and_leaves_the_profile_alone() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, engine) = coordinator_with_mock();
        let window = app.store().snapshot().window_order[0].clone();
        let home = app.store().snapshot().profile_order[0].clone();
        let home_engine = app.engine_profile(&home).expect("home loaded");
        let container = first_container_of(&app, &home);
        let tab = new_tab(&app, &window, "https://doomed.example/", None);
        app.dispatch_action(Action::MoveTabToContainer {
            tab: tab.clone(),
            container: Some(container.clone()),
        })
        .unwrap();
        pump_settled(&app);
        assert_eq!(
            engine_profile_of_tab(&app, &engine, &tab),
            Some(home_engine)
        );
        let walled_page = app.engine_tab(&tab).expect("container page");
        let container_opens = |engine: &ardia_engine::MockBrowserEngine| {
            engine
                .calls()
                .iter()
                .filter(|call| {
                    matches!(call, MockCall::OpenContainerTab(_, Some(id)) if *id == container.to_string())
                })
                .count()
        };
        let opened_before = container_opens(&engine);
        app.dispatch_action(Action::DeleteContainer {
            profile: home,
            container: container.clone(),
        })
        .unwrap();
        pump_settled(&app);
        assert!(engine.calls().contains(&MockCall::ContainerDelete(
            home_engine,
            container.to_string(),
        )));
        assert!(!engine.profile_info(home_engine).unwrap().destroyed);
        let page = app.engine_tab(&tab).expect("the tab reopens");
        assert_ne!(page, walled_page, "the container's page is retired");
        assert_eq!(container_opens(&engine), opened_before);
        assert_eq!(
            engine_profile_of_tab(&app, &engine, &tab),
            Some(home_engine)
        );
    }

    #[test]
    fn clearing_a_container_of_a_never_opened_profile_succeeds_and_a_foreign_one_is_refused() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, engine) = coordinator_with_mock();
        let side = app
            .dispatch_action(Action::CreateProfile {
                name: "Side".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .expect("a profile");
        assert!(app.engine_profile(&side).is_none());
        let banking = first_container_of(&app, &side);
        let answer = app.clear_container_data_for(side, banking);
        pump_settled(&app);
        assert_eq!(futures::executor::block_on(answer), Ok(true));
        let home = app.store().snapshot().profile_order[0].clone();
        let foreign = first_container_of(&app, &home);
        let other = app
            .store()
            .snapshot()
            .profile_order
            .iter()
            .find(|p| **p != home)
            .cloned()
            .expect("the side profile");
        let clears = |engine: &ardia_engine::MockBrowserEngine| {
            engine
                .calls()
                .iter()
                .filter(|call| matches!(call, MockCall::ContainerClear(..)))
                .count()
        };
        let before = clears(&engine);
        let refused = app.clear_container_data_for(other, foreign);
        assert_eq!(futures::executor::block_on(refused), Ok(false));
        assert_eq!(
            clears(&engine),
            before,
            "a foreign container is never cleared"
        );
    }

    #[test]
    fn clearing_profile_data_asks_the_engine_once_for_the_profile_itself() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, engine) = coordinator_with_mock();
        let window = app.store().snapshot().window_order[0].clone();
        let home = app.store().snapshot().profile_order[0].clone();
        let home_engine = app.engine_profile(&home).expect("home loaded");
        let container = first_container_of(&app, &home);
        let tab = new_tab(&app, &window, "https://cookies.example/", None);
        app.dispatch_action(Action::MoveTabToContainer {
            tab: tab.clone(),
            container: Some(container),
        })
        .unwrap();
        pump_settled(&app);
        assert_eq!(
            engine_profile_of_tab(&app, &engine, &tab),
            Some(home_engine)
        );
        let request = ardia_ui::ClearBrowsingData {
            history: false,
            site_data: true,
            since: None,
            started_at: 0,
        };
        let answer = app.clear_browsing_data_for(home, request);
        pump_settled(&app);
        assert_eq!(futures::executor::block_on(answer), Ok(true));
        let cleared: Vec<EngineProfileId> = engine
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::ClearBrowsingData(profile, _) => Some(profile),
                _ => None,
            })
            .collect();
        assert!(cleared.contains(&home_engine));
        assert_eq!(cleared, vec![home_engine]);
    }
}

#[cfg(test)]
mod tests {
    use super::placement::{
        PAGE_SLOT_ATTACH_WAITS, PAGE_SLOT_ATTEMPTS, PAGE_SLOT_RETRY_DELAY,
        PAGE_SLOT_SLOW_ATTACH_DELAY,
    };
    use super::*;
    use crate::control_scope::ControlScope;
    use crate::tab_lifecycle::tests::World;
    use ardia_engine::desktop::{DesktopEngine, DesktopTransport, Done, Sink};
    use ardia_engine::mock::MockCall;
    use ardia_engine::services::{SecretValue, ServiceArgs, ServiceName};
    use ardia_engine::{NativeWindowHandle, PageHole};
    use ardia_ui::{HostCommand, UiHost};
    use parking_lot::Mutex;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[test]
    fn page_slot_placement_retry_hide_and_opening_budget() {
        let frame = Rect::new(240.0, 45.0, 700.0, 560.0);
        let mut placement = SlotPlacement::default();
        let now = Instant::now();
        assert_eq!(
            placement.try_update(Some(frame.into()), now, |_| Ok(())),
            Some(Ok(()))
        );
        let err = EngineError::failed("hide applied without acknowledgment");
        assert_eq!(
            placement.try_update(None, now, |_| Err(err.clone())),
            Some(Err(err))
        );
        assert!(!placement.is_visible());
        assert_eq!(
            placement.try_update(Some(frame.into()), now, |req| {
                assert_eq!(req.map(|target| target.frame), Some(frame));
                Ok(())
            }),
            Some(Ok(()))
        );
        assert!(placement.is_visible());

        let mut placement = SlotPlacement::default();
        let mut now = Instant::now();
        let err = EngineError::failed("show applied without acknowledgment");
        for _ in 0..PAGE_SLOT_ATTEMPTS {
            assert_eq!(
                placement.try_update(Some(frame.into()), now, |_| Err(err.clone())),
                Some(Err(err.clone()))
            );
            assert_eq!(
                placement.try_update(Some(frame.into()), now, |_| unreachable!()),
                None
            );
            now += PAGE_SLOT_RETRY_DELAY;
        }
        assert!(!placement.needs_retry());
        assert_eq!(
            placement.try_update(Some(frame.into()), now, |_| unreachable!()),
            None
        );
        assert_eq!(
            placement.try_update(None, now, |req| {
                assert_eq!(req, None);
                Ok(())
            }),
            Some(Ok(()))
        );
        assert_eq!(placement, SlotPlacement::Hidden);

        let mut placement = SlotPlacement::Placed(frame.into());
        let now = Instant::now();
        let err = EngineError::failed("temporary hide failure");
        assert_eq!(
            placement.try_update(None, now, |_| Err(err.clone())),
            Some(Err(err))
        );
        assert!(placement.needs_retry());
        assert_eq!(
            placement.try_update(None, now + PAGE_SLOT_RETRY_DELAY, |_| Ok(())),
            Some(Ok(()))
        );
        assert_eq!(placement, SlotPlacement::Hidden);

        let mut placement = SlotPlacement::default();
        let mut now = Instant::now();
        let opening = EngineError::failed("that tab is still opening");
        for _ in 0..(PAGE_SLOT_ATTEMPTS + 2) {
            assert_eq!(
                placement.try_update(Some(frame.into()), now, |_| Err(opening.clone())),
                Some(Err(opening.clone()))
            );
            assert!(!placement.needs_retry());
            assert_eq!(placement, SlotPlacement::Hidden);
        }
        let err = EngineError::failed("temporary placement failure");
        for _ in 0..(PAGE_SLOT_ATTEMPTS - 1) {
            assert_eq!(
                placement.try_update(Some(frame.into()), now, |_| Err(err.clone())),
                Some(Err(err.clone()))
            );
            assert!(placement.needs_retry());
            now += PAGE_SLOT_RETRY_DELAY;
        }
        assert_eq!(
            placement.try_update(Some(frame.into()), now, |req| {
                assert_eq!(req.map(|target| target.frame), Some(frame));
                Ok(())
            }),
            Some(Ok(()))
        );
        assert_eq!(placement, SlotPlacement::Placed(frame.into()));

        let menu = PageHole::new(Rect::new(300.0, 200.0, 240.0, 320.0), 12.0);
        let square = PageHole::new(Rect::new(300.0, 200.0, 240.0, 320.0), 0.0);
        let small = Rect::new(1.0, 2.0, 3.0, 4.0);
        let with_menu = SlotTarget {
            frame: small,
            holes: vec![menu],
            radius: 0.0,
            top_radius: 0.0,
        };
        let with_square = SlotTarget {
            frame: small,
            holes: vec![square],
            radius: 0.0,
            top_radius: 0.0,
        };
        let with_radius = SlotTarget {
            frame: small,
            holes: Vec::new(),
            radius: 8.0,
            top_radius: 0.0,
        };
        let with_top_radius = SlotTarget {
            frame: small,
            holes: Vec::new(),
            radius: 0.0,
            top_radius: 8.0,
        };
        assert_ne!(SlotTarget::from(small), with_menu);
        assert_ne!(with_menu, with_square);
        assert_ne!(SlotTarget::from(small), with_radius);
        assert_ne!(with_radius, with_top_radius);
        assert_eq!(
            SlotTarget::from(small),
            SlotTarget {
                frame: small,
                holes: Vec::new(),
                radius: 0.0,
                top_radius: 0.0,
            }
        );
    }

    #[test]
    fn page_slot_waits_for_the_app_to_attach_the_page_without_spending_its_budget() {
        let mut placement = SlotPlacement::default();
        let mut now = Instant::now();
        let frame = Rect::new(240.0, 45.0, 700.0, 560.0);
        let waiting = EngineError::failed("the page is waiting for the app to attach it");
        for _ in 0..(PAGE_SLOT_ATTEMPTS + 5) {
            assert_eq!(
                placement.try_update(Some(frame.into()), now, |_| Err(waiting.clone())),
                Some(Err(waiting.clone()))
            );
            assert!(placement.needs_retry());
            assert_eq!(
                placement.try_update(Some(frame.into()), now, |_| unreachable!()),
                None
            );
            now += PAGE_SLOT_RETRY_DELAY;
        }
        assert_eq!(
            placement.try_update(Some(frame.into()), now, |_| Ok(())),
            Some(Ok(()))
        );
        assert_eq!(placement, SlotPlacement::Placed(frame.into()));
    }

    #[test]
    fn page_slot_keeps_waiting_slowly_for_an_attach_that_comes_late() {
        let mut placement = SlotPlacement::default();
        let mut now = Instant::now();
        let frame = Rect::new(240.0, 45.0, 700.0, 560.0);
        let waiting = EngineError::failed("the page is waiting for the app to attach it");
        for _ in 0..=PAGE_SLOT_ATTACH_WAITS {
            assert!(
                placement
                    .try_update(Some(frame.into()), now, |_| Err(waiting.clone()))
                    .is_some()
            );
            now += PAGE_SLOT_RETRY_DELAY;
        }
        assert!(placement.needs_retry());
        assert_eq!(
            placement.try_update(Some(frame.into()), now, |_| unreachable!()),
            None
        );
        now += PAGE_SLOT_SLOW_ATTACH_DELAY;
        assert_eq!(
            placement.try_update(Some(frame.into()), now, |_| Ok(())),
            Some(Ok(()))
        );
        assert_eq!(placement, SlotPlacement::Placed(frame.into()));
    }

    struct SlotTransport {
        backend: EngineBackend,
        calls: Mutex<Vec<(String, Value)>>,
        call_windows: Mutex<Vec<u64>>,
        fail_shows: Mutex<VecDeque<String>>,
        hold_creates: bool,
        held_creates: Mutex<Vec<Done>>,
        next_tab: AtomicUsize,
        next_view: AtomicUsize,
        speaks_v2: AtomicBool,
        sink: Mutex<Option<Sink>>,
        questions: Mutex<Option<ardia_engine::desktop::Questions>>,
    }

    struct SharedTransport(Arc<SlotTransport>);

    impl DesktopTransport for SharedTransport {
        fn backend(&self) -> EngineBackend {
            self.0.backend
        }
        fn has_host_calls(&self) -> bool {
            true
        }
        fn speaks_v2(&self) -> bool {
            self.0.speaks_v2.load(Ordering::Relaxed)
        }
        fn host_call(&self, verb: &str, args: &Value, window: u64, done: Done) {
            self.0.calls.lock().push((verb.to_owned(), args.clone()));
            self.0.call_windows.lock().push(window);
            if verb == "tab.create" && self.0.hold_creates {
                self.0.held_creates.lock().push(done);
                return;
            }
            let offered_id = args["adopt"]
                .as_str()
                .and_then(|adopt| adopt.strip_prefix("ardiacore:"))
                .and_then(|id| id.parse::<u64>().ok());
            let reply = match verb {
                "tab.create" if offered_id.is_some() => json!({ "tab": offered_id }),
                "tab.create" => json!({
                    "tab": self.0.next_tab.fetch_add(1, Ordering::Relaxed) + 1
                }),
                "tab.show" => match self.0.fail_shows.lock().pop_front() {
                    Some(error) => json!({ "error": error }),
                    None => json!({ "ok": true }),
                },
                "tab.op" if args["op"] == "nativeView" => json!({
                    "handle": (self.0.next_view.fetch_add(1, Ordering::Relaxed) + 4096).to_string()
                }),
                _ => json!({ "ok": true }),
            };
            done(Ok(reply));
        }
        fn engine_call(&self, _: &ServiceName, _: &str, _: ServiceArgs) -> Reply<Value> {
            Reply::ready(Ok(json!({})))
        }
        fn engine_call_secret(
            &self,
            _: &ServiceName,
            _: &str,
            _: ServiceArgs,
        ) -> Reply<SecretValue> {
            Reply::ready(Ok(SecretValue::new(json!({}))))
        }
        fn install_sink(&self, sink: Sink) -> ardia_engine::EngineResult<()> {
            *self.0.sink.lock() = Some(sink);
            Ok(())
        }
        fn install_questions(&self, questions: ardia_engine::desktop::Questions) {
            *self.0.questions.lock() = Some(questions);
        }
        fn abandon_host_calls(&self) {}
        fn cancel_service_calls(&self) {}
    }

    struct SlotApp {
        app: Arc<AppCoordinator>,
        transport: Arc<SlotTransport>,
        window: WindowId,
        tab: TabId,
        frame: Rect,
    }

    impl SlotApp {
        fn build(backend: EngineBackend, hold_creates: bool) -> Self {
            let transport = Arc::new(SlotTransport {
                backend,
                calls: Mutex::new(Vec::new()),
                call_windows: Mutex::new(Vec::new()),
                fail_shows: Mutex::new(VecDeque::new()),
                hold_creates,
                held_creates: Mutex::new(Vec::new()),
                next_tab: AtomicUsize::new(0),
                next_view: AtomicUsize::new(0),
                speaks_v2: AtomicBool::new(false),
                sink: Mutex::new(None),
                questions: Mutex::new(None),
            });
            #[allow(clippy::arc_with_non_send_sync)]
            let engine: Arc<dyn BrowserEngine> =
                Arc::new(DesktopEngine::new(SharedTransport(transport.clone())).unwrap());
            engine.run_with_args(&[]).unwrap();
            let store = Arc::new(crate::test_fixtures::fresh_store(
                ardia_state::ids::IdGen::with_launch("slot-reconcile"),
            ));
            let app = AppCoordinator::new(
                store,
                engine,
                crate::coordinator::CoordinatorConfig {
                    scratch: true,
                    ..Default::default()
                },
            );
            app.set_waker(|| {});
            app.start();
            let window = app.store().snapshot().window_order[0].clone();
            let frame = Rect::new(240.0, 45.0, 700.0, 560.0);
            app.attach_app_window(
                &window,
                NativeWindowHandle(std::ptr::dangling_mut::<std::ffi::c_void>()),
                frame,
            );
            let tab = app
                .dispatch_action(Action::NewTab {
                    window: window.clone(),
                    tab: ardia_state::actions::NewTab {
                        url: Some("https://slot-reconcile.test/".into()),
                        ..Default::default()
                    },
                })
                .unwrap()
                .tab
                .unwrap();
            Self {
                app,
                transport,
                window,
                tab,
                frame,
            }
        }

        fn pump_all(&self) {
            for _ in 0..8 {
                if self.app.pump().rounds == 0 {
                    break;
                }
            }
        }

        fn engine_sends(&self, topic: &str, payload: Value) {
            let sink = self
                .transport
                .sink
                .lock()
                .clone()
                .expect("the engine took a sink");
            sink(
                topic,
                ardia_engine::desktop::HostPayload::Json(&payload.to_string()),
            );
            self.pump_all();
        }

        fn calls_of(&self, wanted: &str) -> Vec<Value> {
            self.transport
                .calls
                .lock()
                .iter()
                .filter(|(verb, _)| verb == wanted)
                .map(|(_, args)| args.clone())
                .collect()
        }

        fn show_calls(&self) -> Vec<Value> {
            self.transport
                .calls
                .lock()
                .iter()
                .filter(|(verb, _)| verb == "tab.show")
                .map(|(_, args)| args.clone())
                .collect()
        }

        fn slots_at(&self, frame: Option<Rect>, holes: Vec<PageHole>) {
            let slots = frame.map_or_else(Vec::new, |r| vec![(self.tab.clone(), r)]);
            let holes = holes.into_iter().map(|h| (self.tab.clone(), h)).collect();
            self.app.page_slots(self.window.clone(), slots, holes);
            self.pump_all();
        }

        fn slots_with_radius_at(
            &self,
            frame: Option<Rect>,
            holes: Vec<PageHole>,
            radius: f64,
            top_radius: f64,
        ) {
            let slots = frame.map_or_else(Vec::new, |r| vec![(self.tab.clone(), r)]);
            let holes = holes.into_iter().map(|h| (self.tab.clone(), h)).collect();
            self.app
                .page_slots_with_radius(self.window.clone(), slots, holes, radius, top_radius);
            self.pump_all();
        }

        fn slots(&self, holes: Vec<PageHole>) {
            self.slots_at(Some(self.frame), holes);
        }

        fn has_retry(&self) -> bool {
            self.app
                .bridge
                .lock()
                .page_slot_retries
                .contains_key(&self.window)
        }

        fn wait_until(&self, done: impl Fn(&SlotApp) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline && !done(self) {
                std::thread::sleep(Duration::from_millis(10));
                self.pump_all();
            }
        }

        fn fail_next_show(&self, msg: &str) {
            self.transport.fail_shows.lock().push_back(msg.into());
        }
    }

    #[test]
    fn desktop_f12_tracks_the_inspected_tab_through_toggles_and_native_close() {
        for backend in [EngineBackend::Linux, EngineBackend::Windows] {
            let _scope = ControlScope::isolated();
            let h = SlotApp::build(backend, false);
            h.transport.speaks_v2.store(true, Ordering::Relaxed);
            h.slots(Vec::new());
            let key = h.show_calls()[0]["key"].clone();
            let changed = |open: bool| {
                h.engine_sends(
                    "bridge",
                    json!({"event": "devToolsChanged", "key": key, "open": open}),
                );
                assert_eq!(h.app.devtools_open(&h.tab), open);
            };
            let f12 = |expected: &str| {
                h.transport.calls.lock().clear();
                h.app.send(HostCommand::ToggleDevTools(h.tab.clone()));
                let calls = h.transport.calls.lock();
                let actions: Vec<_> = calls
                    .iter()
                    .filter(|(_, args)| args["key"] == key)
                    .filter_map(|(verb, args)| match verb.as_str() {
                        "tab.call" if args["method"] == "showDevTools" => Some("showDevTools"),
                        "tab.op" if args["op"] == "closeDevTools" => Some("closeDevTools"),
                        _ => None,
                    })
                    .collect();
                assert_eq!(actions, [expected], "{backend:?}");
            };

            f12("showDevTools");
            changed(true);
            f12("closeDevTools");
            changed(false);
            f12("showDevTools");
            changed(true);
            changed(false);
            f12("showDevTools");
            changed(true);

            let other = h
                .app
                .dispatch_action(Action::NewTab {
                    window: h.window.clone(),
                    tab: ardia_state::actions::NewTab {
                        url: Some("https://slot-reconcile.test/other".into()),
                        ..Default::default()
                    },
                })
                .unwrap()
                .tab
                .unwrap();
            h.pump_all();
            assert!(h.app.devtools_open(&h.tab));
            assert!(!h.app.devtools_open(&other));
            changed(false);
            assert!(!h.app.devtools_open(&other));
            changed(true);
            h.engine_sends("tab", json!({"key": key, "name": "windowClose"}));
            assert!(!h.app.devtools_open(&h.tab));
            assert!(!h.app.devtools_open(&other));
        }
    }

    #[test]
    fn auto_pip_refocuses_the_selected_desktop_slot() {
        let _scope = ControlScope::isolated();
        for backend in [EngineBackend::Linux, EngineBackend::Windows] {
            let h = SlotApp::build(backend, false);
            h.slots(Vec::new());
            let key = h.show_calls()[0]["key"].clone();
            let selected = h
                .app
                .dispatch_action(Action::NewTab {
                    window: h.window.clone(),
                    tab: ardia_state::actions::NewTab {
                        url: Some("https://slot-reconcile.test/next".into()),
                        ..Default::default()
                    },
                })
                .unwrap()
                .tab
                .unwrap();
            h.app.page_slots(
                h.window.clone(),
                vec![(selected.clone(), h.frame)],
                Vec::new(),
            );
            h.pump_all();
            let take = || h.app.take_pages_to_refocus(&h.window);
            take();
            for kind in ["document", "video"] {
                let pip = |active: bool| {
                    let state = json!({"active": active, "kind": kind});
                    h.engine_sends(
                        "bridge",
                        json!({"event": "pip", "key": key, "state": state}),
                    );
                };
                pip(true);
                assert_eq!(take(), vec![selected.clone()], "{backend:?} {kind}");
                pip(false);
                assert!(take().is_empty());
            }
        }
    }

    #[test]
    fn a_plugin_viewport_materializes_an_inactive_tab_and_keeps_its_page_slot() {
        for backend in [EngineBackend::Linux, EngineBackend::Windows] {
            let h = SlotApp::build(backend, false);
            let side = h
                .app
                .dispatch_action(Action::NewTab {
                    window: h.window.clone(),
                    tab: ardia_state::actions::NewTab {
                        url: Some("https://slot-reconcile.test/side".into()),
                        background: true,
                        ..Default::default()
                    },
                })
                .unwrap()
                .tab
                .unwrap();
            h.pump_all();
            let side_frame = Rect::new(960.0, 45.0, 300.0, 560.0);
            let both = || vec![(h.tab.clone(), h.frame), (side.clone(), side_frame)];
            let side_shows = |h: &SlotApp| {
                h.show_calls()
                    .iter()
                    .filter(|args| args["visible"] == json!(true) && args["width"] == json!(300.0))
                    .count()
            };
            h.app.page_slots(h.window.clone(), both(), Vec::new());
            h.pump_all();
            assert_eq!(
                side_shows(&h),
                0,
                "{backend:?}: a frame for a tab nothing mounted is ignored"
            );

            h.app
                .set_mounted_viewports(h.window.clone(), vec![side.clone()]);
            h.app.page_slots(h.window.clone(), both(), Vec::new());
            h.pump_all();
            let side_engine = h
                .app
                .engine_tab(&side)
                .expect("the mounted tab is materialized");
            assert_eq!(
                side_shows(&h),
                1,
                "{backend:?}: the mounted tab takes its frame"
            );
            assert!(
                h.app
                    .bridge
                    .lock()
                    .placed_slots
                    .get(&h.window)
                    .and_then(|slots| slots.get(&side_engine))
                    .is_some_and(SlotPlacement::is_visible),
                "{backend:?}: the mounted tab's page slot is kept"
            );
            let state = h.app.store().snapshot();
            assert_eq!(
                state
                    .active_tab(h.window.as_str())
                    .map(|tab| tab.id.clone()),
                Some(h.tab.clone()),
                "{backend:?}: mounting a viewport never changes the active tab"
            );
            let active_engine = h.app.bridge.lock().engine_active.get(&h.window).copied();
            assert_eq!(active_engine, h.app.engine_tab(&h.tab));
            h.app.reconcile();
            h.pump_all();
            assert_eq!(
                side_shows(&h),
                1,
                "{backend:?}: a later pass keeps the frame"
            );

            h.app.set_mounted_viewports(h.window.clone(), Vec::new());
            h.app
                .page_slots(h.window.clone(), vec![(h.tab.clone(), h.frame)], Vec::new());
            h.pump_all();
            assert!(
                !h.app
                    .bridge
                    .lock()
                    .placed_slots
                    .get(&h.window)
                    .and_then(|slots| slots.get(&side_engine))
                    .is_some_and(SlotPlacement::is_visible),
                "{backend:?}: an unmounted viewport gives up its slot"
            );
        }
    }

    #[test]
    fn a_reserved_shortcut_pressed_in_a_linux_page_runs_ardias_command_in_that_window() {
        use ardia_engine::{KeyEvent, KeyEventKind, Modifiers};
        let press = |key_code: u16, characters: &str, modifiers: Modifiers| KeyEvent {
            kind: KeyEventKind::Down,
            key_code,
            characters: String::new(),
            characters_ignoring_modifiers: characters.to_owned(),
            modifiers,
            is_repeat: false,
        };
        let ctrl = Modifiers::CONTROL;
        let h = SlotApp::build(EngineBackend::Linux, false);
        let engine_window = h.app.engine_window(&h.window).expect("attached");
        h.app.take_effects();
        for (event, id) in [
            (press(0x54, "t", ctrl), "newTab"),
            (press(0x4C, "l", ctrl), "focusCommandBar"),
            (press(0xBC, ",", ctrl), "openSettings"),
            (press(0x7B, "", Modifiers::NONE), "toggleDevTools"),
            (press(0x57, "w", ctrl), "closeTab"),
            (press(0x54, "T", ctrl | Modifiers::SHIFT), "reopenClosedTab"),
            (press(0x09, "\t", ctrl), "tabSwitcher:forward"),
        ] {
            assert!(
                h.app.take_linux_page_shortcut(engine_window, &event),
                "{id} is taken from the page"
            );
            let effects = h.app.take_effects();
            let [
                ShellEffect::RunPageShortcut {
                    window, command, ..
                },
            ] = effects.as_slice()
            else {
                panic!("{id} runs as a page shortcut: {effects:?}");
            };
            assert_eq!((window, command.as_str()), (&h.window, id));
        }
        let safe_mode_key = press(0x52, "R", ctrl | Modifiers::OPTION | Modifiers::SHIFT);
        assert!(
            !h.app.bridge.lock().chrome_recoverable.contains(&h.window),
            "no plugin chrome is showing"
        );
        assert!(
            h.app
                .take_linux_page_shortcut(engine_window, &safe_mode_key),
            "a focused page always hands the Safe Mode chord to Ardia"
        );
        let safe_effects = h.app.take_effects();
        assert!(matches!(
            safe_effects.as_slice(),
            [ShellEffect::RunPageShortcut { window, command, .. }]
                if window == &h.window && command == ardia_ui::keybindings::SAFE_MODE_COMMAND
        ));
        for event in [
            press(0x31, "&", ctrl),
            press(0x43, "c", ctrl),
            press(0x56, "v", ctrl),
            press(0x54, "t", Modifiers::NONE),
        ] {
            assert!(!h.app.take_linux_page_shortcut(engine_window, &event));
        }
        let policy = crate::policy::AppPolicy::new(Arc::downgrade(&h.app), Vec::new());
        assert!(ardia_engine::HostPolicy::pre_handle_key(
            &policy,
            engine_window,
            &press(0x4C, "l", ctrl)
        ));
        assert_eq!(h.app.take_effects().len(), 1);
        let mut released = press(0x54, "t", ctrl);
        released.kind = KeyEventKind::Up;
        assert!(!h.app.take_linux_page_shortcut(engine_window, &released));
        assert!(h.app.take_effects().is_empty());

        let ctrl_tab = ardia_state::shortcuts::Modifiers {
            command: true,
            ..ardia_state::shortcuts::Modifiers::NONE
        };
        let hold_of = |effects: Vec<ShellEffect>| match effects.as_slice() {
            [ShellEffect::RunPageShortcut { hold, .. }] => *hold,
            other => panic!("one page shortcut: {other:?}"),
        };
        assert_eq!(h.app.linux_page_keys_held(ctrl_tab), None);
        assert!(
            h.app
                .take_linux_page_shortcut(engine_window, &press(0x09, "\t", ctrl))
        );
        let hold = hold_of(h.app.take_effects());
        assert_eq!(
            h.app.linux_page_keys_held(ctrl_tab),
            None,
            "a queued shortcut changes nothing until its action runs"
        );
        let mut control_up = press(0x11, "", ctrl);
        control_up.kind = KeyEventKind::Up;
        assert!(
            !h.app.take_linux_page_shortcut(engine_window, &control_up),
            "a released modifier is never taken from the page"
        );
        h.app.step_linux_page_hold(
            hold,
            crate::linux_page_keys::HoldStep::Activate {
                window_active: true,
            },
        );
        assert_eq!(h.app.linux_page_keys_held(ctrl_tab), Some(false));
        assert!(
            !ardia_ui::UiHost::switcher_keys_held(&*h.app, ctrl_tab),
            "Control let go before the queued Ctrl+Tab ran, so the switcher commits instead of staying open"
        );
        h.app
            .step_linux_page_hold(hold, crate::linux_page_keys::HoldStep::Finish);
        assert_eq!(
            h.app.linux_page_keys_held(ctrl_tab),
            None,
            "once the command ran, the switcher follows GPUI's own key state again"
        );

        let windows = SlotApp::build(EngineBackend::Windows, false);
        let engine_window = windows
            .app
            .engine_window(&windows.window)
            .expect("attached");
        assert!(
            !windows
                .app
                .take_linux_page_shortcut(engine_window, &press(0x54, "t", ctrl)),
            "only the Linux engine asks before a page sees its keys"
        );
    }

    #[test]
    fn a_reserved_linux_page_shortcut_is_taken_while_the_bridge_is_busy() {
        use ardia_engine::{KeyEvent, KeyEventKind, Modifiers};
        let key = |key_code: u16, characters: &str, kind: KeyEventKind| KeyEvent {
            kind,
            key_code,
            characters: String::new(),
            characters_ignoring_modifiers: characters.to_owned(),
            modifiers: Modifiers::CONTROL,
            is_repeat: false,
        };
        let h = SlotApp::build(EngineBackend::Linux, false);
        let engine_window = h.app.engine_window(&h.window).expect("attached");
        h.app.take_effects();
        let ctrl_tab = ardia_state::shortcuts::Modifiers {
            command: true,
            ..ardia_state::shortcuts::Modifiers::NONE
        };
        let policy = crate::policy::AppPolicy::new(Arc::downgrade(&h.app), Vec::new());
        let busy = h.app.bridge.lock();
        assert!(
            ardia_engine::HostPolicy::pre_handle_key(
                &policy,
                engine_window,
                &key(0x54, "t", KeyEventKind::Down)
            ),
            "Ctrl+T in a focused page reaches Ardia even while a reconcile holds the bridge"
        );
        assert!(
            h.app
                .take_linux_page_shortcut(engine_window, &key(0x09, "\t", KeyEventKind::Down))
        );
        assert!(
            !h.app
                .take_linux_page_shortcut(engine_window, &key(0x11, "", KeyEventKind::Up))
        );
        assert_eq!(h.app.linux_page_keys_held(ctrl_tab), None);
        drop(busy);
        let effects = h.app.take_effects();
        let commands: Vec<_> = effects
            .iter()
            .map(|effect| match effect {
                ShellEffect::RunPageShortcut {
                    window, command, ..
                } => (window.clone(), command.clone()),
                other => panic!("only page shortcuts run: {other:?}"),
            })
            .collect();
        assert_eq!(
            commands,
            vec![
                (h.window.clone(), "newTab".to_owned()),
                (h.window.clone(), "tabSwitcher:forward".to_owned()),
            ]
        );
    }

    #[test]
    fn the_safe_mode_chord_is_taken_from_a_focused_mac_page_before_it_can_swallow_it() {
        use ardia_engine::{KeyEvent, KeyEventKind, Modifiers};
        let key = |characters: &str, modifiers: Modifiers, kind: KeyEventKind| KeyEvent {
            kind,
            key_code: 15,
            characters: String::new(),
            characters_ignoring_modifiers: characters.to_owned(),
            modifiers,
            is_repeat: false,
        };
        let safe = Modifiers::COMMAND | Modifiers::OPTION | Modifiers::SHIFT;
        let h = SlotApp::build(EngineBackend::Mac, false);
        let engine_window = h.app.engine_window(&h.window).expect("attached");
        h.app.take_effects();
        let policy = crate::policy::AppPolicy::new(Arc::downgrade(&h.app), Vec::new());
        assert!(ardia_engine::HostPolicy::pre_handle_key(
            &policy,
            engine_window,
            &key("R", safe, KeyEventKind::Down)
        ));
        let effects = h.app.take_effects();
        assert!(
            matches!(
                effects.as_slice(),
                [ShellEffect::RunCommand { window, command, .. }]
                    if window == &h.window && command == ardia_ui::keybindings::SAFE_MODE_COMMAND
            ),
            "{effects:?}"
        );
        for (characters, modifiers, kind) in [
            ("R", safe, KeyEventKind::Up),
            (
                "R",
                Modifiers::COMMAND | Modifiers::SHIFT,
                KeyEventKind::Down,
            ),
            ("S", safe, KeyEventKind::Down),
        ] {
            assert!(
                !h.app
                    .take_mac_safe_mode_key(engine_window, &key(characters, modifiers, kind))
            );
        }
        assert!(h.app.take_effects().is_empty());
        let linux = SlotApp::build(EngineBackend::Linux, false);
        let linux_window = linux.app.engine_window(&linux.window).expect("attached");
        assert!(
            !linux
                .app
                .take_mac_safe_mode_key(linux_window, &key("R", safe, KeyEventKind::Down))
        );
    }

    #[test]
    fn copy_url_preempts_page_keydown_even_when_rebound() {
        use ardia_engine::{KeyEvent, KeyEventKind, Modifiers};
        use ardia_state::shortcuts::Shortcut;

        let _scope = crate::control_scope::ControlScope::isolated();
        for (backend, primary, c, f8, function) in [
            (EngineBackend::Mac, Modifiers::COMMAND, 8, 100, "\u{f70b}"),
            (EngineBackend::Linux, Modifiers::CONTROL, 0x43, 0x77, ""),
        ] {
            let h = SlotApp::build(backend, false);
            let engine_window = h.app.engine_window(&h.window).expect("attached");
            let policy = crate::policy::AppPolicy::new(Arc::downgrade(&h.app), Vec::new());
            let copy = KeyEvent {
                key_code: c,
                characters_ignoring_modifiers: "C".into(),
                modifiers: primary | Modifiers::SHIFT,
                ..KeyEvent::default()
            };
            let rebound = KeyEvent {
                key_code: f8,
                characters_ignoring_modifiers: function.into(),
                ..KeyEvent::default()
            };
            let preflight = |event: &KeyEvent, taken| {
                h.app.take_effects();
                let handled = ardia_engine::policy::decide(
                    &policy,
                    &|| true,
                    &json!({"question": "preHandleKey", "window": engine_window.get(), "event": event}),
                );
                assert_eq!(handled, Some(taken), "{backend:?} {event:?}");
                let effects = h.app.take_effects();
                if taken {
                    assert!(
                        matches!(
                            effects.as_slice(),
                            [ShellEffect::RunCommand { window, command, .. } |
                             ShellEffect::RunPageShortcut { window, command, .. }]
                                if window == &h.window && command == "copyUrl"
                        ),
                        "{effects:?}"
                    );
                } else {
                    assert!(effects.is_empty(), "{effects:?}");
                }
                if backend == EngineBackend::Mac && event.kind == KeyEventKind::Down {
                    let in_devtools = crate::mac_switcher_keys::mac_page_command(
                        &h.app,
                        &h.app.store().snapshot(),
                        &h.window,
                        event,
                        ardia_ui::keybindings::PageKeyReach::Reserved,
                        || true,
                    );
                    assert_eq!(
                        in_devtools.as_deref(),
                        (taken && event.key_code == f8).then_some("copyUrl")
                    );
                }
            };
            preflight(&copy, true);
            preflight(
                &KeyEvent {
                    kind: KeyEventKind::Up,
                    ..copy.clone()
                },
                false,
            );
            preflight(&rebound, false);
            let f8 = Shortcut::parse_glyphs("F8").unwrap();
            for shortcut in [Some(f8), None] {
                h.app
                    .dispatch_action(Action::SetShortcut {
                        id: "copyUrl".into(),
                        shortcut,
                    })
                    .unwrap();
                preflight(&copy, false);
                preflight(&rebound, shortcut.is_some());
            }
        }
    }

    #[test]
    fn mac_page_option_shortcut_waits_for_an_unclaimed_key_when_editing_is_unknown() {
        use ardia_engine::{HostPolicy, KeyEvent, Modifiers};
        use ardia_state::shortcuts::Shortcut;

        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Mac, false);
        let window = h.app.engine_window(&h.window).unwrap();
        let policy = crate::policy::AppPolicy::new(Arc::downgrade(&h.app), Vec::new());
        let event = KeyEvent {
            key_code: 37,
            characters: "@".into(),
            characters_ignoring_modifiers: "l".into(),
            modifiers: Modifiers::OPTION,
            ..KeyEvent::default()
        };
        h.app
            .dispatch_action(Action::SetShortcut {
                id: "toggleSidebar".into(),
                shortcut: Shortcut::parse_glyphs("⌥L"),
            })
            .unwrap();
        h.pump_all();
        h.app.take_effects();
        assert_eq!(ardia_ui::UiHost::page_editing_text(&*h.app, &h.tab), None);
        assert!(!policy.pre_handle_key(window, &event));
        assert!(h.app.take_effects().is_empty());
        assert!(policy.handle_key(window, &event));
        assert!(matches!(h.app.take_effects().as_slice(),
            [ShellEffect::RunCommand { command, .. }] if command == "toggleSidebar"
        ));
        assert!(!policy.handle_key(
            window,
            &KeyEvent {
                modifiers: Modifiers::COMMAND,
                ..event
            }
        ));
    }

    #[test]
    fn mac_page_key_preflight_returns_only_away_pins_before_a_link_can_open() {
        use ardia_engine::{KeyEvent, Modifiers};
        use ardia_state::actions::{NewTab, PageUpdate};
        use ardia_state::model::TabPin;

        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Mac, false);
        let engine_window = h.app.engine_window(&h.window).expect("attached");
        let policy = crate::policy::AppPolicy::new(Arc::downgrade(&h.app), Vec::new());
        let event = KeyEvent {
            key_code: 36,
            characters_ignoring_modifiers: "\r".into(),
            modifiers: Modifiers::COMMAND,
            ..KeyEvent::default()
        };
        let pre_handle =
            || ardia_engine::HostPolicy::pre_handle_key(&policy, engine_window, &event);
        let focus_link = |tab: &TabId, frame: &str, focused: bool| {
            h.app
                .apply_counted_events(vec![crate::counted::Counted::new(
                    ardia_engine::EngineEvent::PageMessage {
                        tab: h.app.engine_tab(tab).unwrap(),
                        message: ardia_engine::PageMessage {
                            kind: "linkFocus".into(),
                            json: focused.to_string(),
                            frame_id: frame.into(),
                            main_frame: frame == "main",
                            origin: None,
                        },
                    },
                )]);
        };
        h.pump_all();
        focus_link(&h.tab, "main", true);
        assert!(!pre_handle(), "an unpinned page keeps the link activation");
        for (pin, away) in [
            (TabPin::Row, "https://mail.test/message"),
            (TabPin::TILE, "https://mail.test/#sent"),
        ] {
            let tab = h
                .app
                .dispatch_action(Action::NewTab {
                    window: h.window.clone(),
                    tab: NewTab {
                        url: Some("https://mail.test/#inbox".into()),
                        pin: Some(pin),
                        ..Default::default()
                    },
                })
                .unwrap()
                .tab
                .unwrap();
            h.pump_all();
            focus_link(&tab, "main", true);
            assert!(!pre_handle(), "a pin at home keeps the link activation");
            let visit = |url: &str| {
                h.app
                    .dispatch_action(Action::UpdatePage {
                        tab: tab.clone(),
                        update: PageUpdate {
                            url: Some(url.into()),
                            ..Default::default()
                        },
                    })
                    .unwrap();
            };
            visit("https://mail.test/?utm_source=feed#inbox");
            focus_link(&tab, "main", true);
            assert!(!pre_handle(), "tracking tags keep the link activation");
            visit(away);
            focus_link(&tab, "main", false);
            assert!(!pre_handle(), "the editor keeps its submit shortcut");
            focus_link(&tab, "child", true);
            focus_link(&tab, "main", false);
            h.app.take_effects();
            assert!(
                pre_handle(),
                "Chromium must not activate the link at {away}"
            );
            let effects = h.app.take_effects();
            assert!(
                matches!(
                    effects.as_slice(),
                    [ShellEffect::RunCommand { window, command, .. }]
                        if window == &h.window && command == "returnToPinnedUrl"
                ),
                "{effects:?}"
            );
            h.app
                .dispatch_action(Action::SetShortcut {
                    id: "returnToPinnedUrl".into(),
                    shortcut: None,
                })
                .unwrap();
            assert!(!pre_handle(), "the disabled binding stays with the link");
            h.app
                .dispatch_action(Action::SetShortcut {
                    id: "returnToPinnedUrl".into(),
                    shortcut: ardia_state::shortcuts::Shortcut::parse_glyphs("⌥L"),
                })
                .unwrap();
            let option = KeyEvent {
                key_code: 37,
                characters: "@".into(),
                characters_ignoring_modifiers: "l".into(),
                modifiers: Modifiers::OPTION,
                ..KeyEvent::default()
            };
            focus_link(&tab, "child", false);
            assert!(!ardia_engine::HostPolicy::pre_handle_key(
                &policy,
                engine_window,
                &option
            ));
            assert!(ardia_engine::HostPolicy::handle_key(
                &policy,
                engine_window,
                &option
            ));
            h.app
                .dispatch_action(Action::ReturnToPinnedUrl { tab: tab.clone() })
                .unwrap();
            visit("https://mail.test/#inbox");
            assert!(!ardia_engine::HostPolicy::handle_key(
                &policy,
                engine_window,
                &option
            ));
            h.app
                .dispatch_action(Action::ResetShortcut {
                    id: "returnToPinnedUrl".into(),
                })
                .unwrap();
        }
    }

    #[test]
    fn mac_page_returns_to_the_pinned_url_while_the_bridge_is_busy() {
        use ardia_engine::{KeyEvent, Modifiers};
        use ardia_state::actions::{NewTab, PageUpdate};
        use ardia_state::model::TabPin;

        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Mac, false);
        let engine_window = h.app.engine_window(&h.window).expect("attached");
        let policy = crate::policy::AppPolicy::new(Arc::downgrade(&h.app), Vec::new());
        let event = KeyEvent {
            key_code: 36,
            characters_ignoring_modifiers: "\r".into(),
            modifiers: Modifiers::COMMAND,
            ..KeyEvent::default()
        };
        let tab = h
            .app
            .dispatch_action(Action::NewTab {
                window: h.window.clone(),
                tab: NewTab {
                    url: Some("https://mail.test/#inbox".into()),
                    pin: Some(TabPin::Row),
                    ..Default::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        h.pump_all();
        h.app
            .dispatch_action(Action::UpdatePage {
                tab: tab.clone(),
                update: PageUpdate {
                    url: Some("https://mail.test/message".into()),
                    ..Default::default()
                },
            })
            .unwrap();
        h.app
            .apply_counted_events(vec![crate::counted::Counted::new(
                ardia_engine::EngineEvent::PageMessage {
                    tab: h.app.engine_tab(&tab).unwrap(),
                    message: ardia_engine::PageMessage {
                        kind: "linkFocus".into(),
                        json: "true".into(),
                        frame_id: "main".into(),
                        main_frame: true,
                        origin: None,
                    },
                },
            )]);
        h.app.take_effects();
        let busy = h.app.bridge.lock();
        assert!(
            ardia_engine::HostPolicy::pre_handle_key(&policy, engine_window, &event),
            "the return chord in a focused page reaches Ardia even while a reconcile holds the bridge"
        );
        drop(busy);
        let effects = h.app.take_effects();
        assert!(
            matches!(
                effects.as_slice(),
                [ShellEffect::RunCommand { window, command, .. }]
                    if window == &h.window && command == "returnToPinnedUrl"
            ),
            "{effects:?}"
        );
    }

    #[test]
    fn mac_page_key_preflight_reserves_both_tab_switcher_directions() {
        use ardia_engine::{KeyEvent, KeyEventKind, Modifiers};
        use ardia_state::ctrl_tab_keys::{SWITCHER_BACKWARD, SWITCHER_FORWARD};

        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Mac, false);
        let engine_window = h.app.engine_window(&h.window).expect("attached");
        h.app.take_effects();
        let policy = crate::policy::AppPolicy::new(Arc::downgrade(&h.app), Vec::new());
        let backtab = Modifiers::CONTROL | Modifiers::SHIFT;
        let event = |characters: &str, modifiers| KeyEvent {
            kind: KeyEventKind::Down,
            key_code: 48,
            characters_ignoring_modifiers: characters.to_owned(),
            modifiers,
            ..KeyEvent::default()
        };
        let pre_handle = |event| {
            ardia_engine::policy::decide(
                &policy,
                &|| true,
                &json!({"question": "preHandleKey", "window": engine_window.get(), "event": event}),
            ) == Some(true)
        };
        for (characters, modifiers, expected) in [
            ("\u{19}", backtab, SWITCHER_BACKWARD),
            ("\t", Modifiers::CONTROL, SWITCHER_FORWARD),
        ] {
            assert!(
                pre_handle(event(characters, modifiers)),
                "the focused Chromium page must hand {expected} to Ardia"
            );
            let effects = h.app.take_effects();
            assert!(
                matches!(
                    effects.as_slice(),
                    [ShellEffect::RunCommand { window, command, .. }]
                        if window == &h.window && command == expected
                ),
                "{effects:?}"
            );
        }
        let release = KeyEvent {
            kind: KeyEventKind::Up,
            ..event("\t", Modifiers::CONTROL)
        };
        for (left_to_page, what) in [
            (release, "the Tab release"),
            (
                event("\t", Modifiers::CONTROL | Modifiers::OPTION),
                "Control+Option+Tab",
            ),
            (event("\t", Modifiers::NONE), "a plain Tab"),
        ] {
            assert!(!pre_handle(left_to_page), "{what} stays with the page");
        }
        h.app
            .dispatch_action(Action::SetShortcut {
                id: SWITCHER_BACKWARD.to_owned(),
                shortcut: None,
            })
            .expect("the shortcut can be disabled");
        assert!(!pre_handle(event("\u{19}", backtab)));
        assert!(h.app.take_effects().is_empty());
    }

    #[test]
    fn mac_page_key_preflight_reserves_rebound_tab_switcher_shortcuts() {
        use ardia_engine::{KeyEvent, KeyEventKind, Modifiers};
        use ardia_state::ctrl_tab_keys::{SWITCHER_BACKWARD, SWITCHER_FORWARD};
        use ardia_state::shortcuts::{Key, Modifiers as ShortcutModifiers, Shortcut};

        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Mac, false);
        let engine_window = h.app.engine_window(&h.window).expect("attached");
        let cmd_backtick = Shortcut::new(Key::Char('`'), ShortcutModifiers::COMMAND);
        let cmd_shift_backtick = Shortcut::new(
            Key::Char('`'),
            ShortcutModifiers {
                command: true,
                shift: true,
                ..ShortcutModifiers::NONE
            },
        );
        h.app
            .dispatch_action(Action::SetShortcut {
                id: SWITCHER_FORWARD.to_owned(),
                shortcut: Some(cmd_backtick),
            })
            .expect("forward shortcut rebound");
        h.app
            .dispatch_action(Action::SetShortcut {
                id: SWITCHER_BACKWARD.to_owned(),
                shortcut: Some(cmd_shift_backtick),
            })
            .expect("backward shortcut rebound");
        h.app.take_effects();
        let policy = crate::policy::AppPolicy::new(Arc::downgrade(&h.app), Vec::new());
        let event = |key_code, characters: &str, modifiers| KeyEvent {
            kind: KeyEventKind::Down,
            key_code,
            characters_ignoring_modifiers: characters.to_owned(),
            modifiers,
            ..KeyEvent::default()
        };
        let pre_handle = |event| {
            ardia_engine::policy::decide(
                &policy,
                &|| true,
                &json!({"question": "preHandleKey", "window": engine_window.get(), "event": event}),
            ) == Some(true)
        };
        let cmd_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        for (characters, modifiers, expected) in [
            ("`", Modifiers::COMMAND, SWITCHER_FORWARD),
            ("~", cmd_shift, SWITCHER_BACKWARD),
            ("`", cmd_shift, SWITCHER_BACKWARD),
        ] {
            assert!(
                pre_handle(event(50, characters, modifiers)),
                "rebound {expected} ({characters:?}) must be taken before Chromium or AppKit"
            );
            let effects = h.app.take_effects();
            assert!(
                matches!(
                    effects.as_slice(),
                    [ShellEffect::RunCommand { window, command, .. }]
                        if window == &h.window && command == expected
                ),
                "{effects:?}"
            );
        }
        let release = KeyEvent {
            kind: KeyEventKind::Up,
            ..event(50, "`", Modifiers::COMMAND)
        };
        for (left_to_page, what) in [
            (release, "the backtick release"),
            (event(50, "`", Modifiers::NONE), "a plain backtick"),
            (
                event(48, "\t", Modifiers::CONTROL),
                "unbound Ctrl+Tab after rebind",
            ),
            (
                event(48, "\u{19}", Modifiers::CONTROL | Modifiers::SHIFT),
                "unbound Ctrl+Shift+Tab after rebind",
            ),
        ] {
            assert!(!pre_handle(left_to_page), "{what} stays with the page");
        }
        h.app
            .dispatch_action(Action::SetShortcut {
                id: SWITCHER_FORWARD.to_owned(),
                shortcut: None,
            })
            .expect("the rebound shortcut can be disabled");
        assert!(!pre_handle(event(50, "`", Modifiers::COMMAND)));
        assert!(h.app.take_effects().is_empty());
    }

    #[test]
    fn undo_keys_reach_a_linux_page_first_and_tab_history_only_when_it_has_nothing_to_undo() {
        let _scope = crate::control_scope::ControlScope::isolated();
        use ardia_engine::{KeyEvent, KeyEventKind, Modifiers};
        let press = |characters: &str, modifiers: Modifiers| KeyEvent {
            kind: KeyEventKind::Down,
            key_code: 0x5A,
            characters: String::new(),
            characters_ignoring_modifiers: characters.to_owned(),
            modifiers,
            is_repeat: false,
        };
        let h = SlotApp::build(EngineBackend::Linux, false);
        let engine_window = h.app.engine_window(&h.window).expect("attached");
        let policy = crate::policy::AppPolicy::new(Arc::downgrade(&h.app), Vec::new());
        h.app.take_effects();
        for (event, id) in [
            (press("z", Modifiers::CONTROL), "std:undo:"),
            (
                press("Z", Modifiers::CONTROL | Modifiers::SHIFT),
                "std:redo:",
            ),
        ] {
            assert!(
                !ardia_engine::HostPolicy::pre_handle_key(&policy, engine_window, &event),
                "{id}: the page gets the key first, so its own edits undo"
            );
            assert!(h.app.take_effects().is_empty());
            assert!(
                ardia_engine::HostPolicy::handle_key(&policy, engine_window, &event),
                "{id}: a key the page had nothing to undo with comes back to Ardia"
            );
            let effects = h.app.take_effects();
            let [
                ShellEffect::RunPageShortcut {
                    window, command, ..
                },
            ] = effects.as_slice()
            else {
                panic!("{id} runs as a page shortcut: {effects:?}");
            };
            assert_eq!((window, command.as_str()), (&h.window, id));
        }
    }

    #[test]
    fn a_shortcut_a_linux_page_leaves_alone_runs_ardias_command_not_chromiums() {
        let _scope = crate::control_scope::ControlScope::isolated();
        use ardia_engine::{KeyEvent, KeyEventKind, Modifiers};
        let press = |key_code: u16, characters: &str, modifiers: Modifiers| KeyEvent {
            kind: KeyEventKind::Down,
            key_code,
            characters: String::new(),
            characters_ignoring_modifiers: characters.to_owned(),
            modifiers,
            is_repeat: false,
        };
        let ctrl = Modifiers::CONTROL;
        let h = SlotApp::build(EngineBackend::Linux, false);
        let engine_window = h.app.engine_window(&h.window).expect("attached");
        let policy = crate::policy::AppPolicy::new(Arc::downgrade(&h.app), Vec::new());
        h.app.take_effects();
        for (event, id) in [
            (press(0x4A, "j", ctrl), "downloads"),
            (press(0x0D, "\r", ctrl), "returnToPinnedUrl"),
            (press(0x75, "", Modifiers::NONE), "focusCommandBar"),
            (press(0x53, "s", ctrl), "toggleSidebar"),
            (press(0x54, "t", ctrl), "newTab"),
        ] {
            assert!(
                ardia_engine::HostPolicy::handle_key(&policy, engine_window, &event),
                "{id} never reaches Chromium's own accelerators"
            );
            let effects = h.app.take_effects();
            let [
                ShellEffect::RunPageShortcut {
                    window, command, ..
                },
            ] = effects.as_slice()
            else {
                panic!("{id} runs as a page shortcut: {effects:?}");
            };
            assert_eq!((window, command.as_str()), (&h.window, id));
        }
        assert!(
            !h.app
                .take_linux_page_shortcut(engine_window, &press(0x4A, "j", ctrl)),
            "the page sees an unreserved shortcut first"
        );
        let mut released = press(0x4A, "j", ctrl);
        released.kind = KeyEventKind::Up;
        for event in [
            press(0x43, "c", ctrl),
            press(0x41, "a", ctrl),
            press(0x46, "f", ctrl),
            press(0x50, "p", ctrl),
            press(0x4A, "j", Modifiers::NONE),
            released,
        ] {
            assert!(
                !ardia_engine::HostPolicy::handle_key(&policy, engine_window, &event),
                "{event:?} stays with Chromium"
            );
        }
        assert!(h.app.take_effects().is_empty());
    }

    #[test]
    fn a_windows_page_hands_unhandled_reload_and_find_keys_to_its_window() {
        use ardia_engine::Modifiers;

        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Windows, false);
        h.slots(Vec::new());
        h.app
            .engine()
            .unwrap()
            .set_policy(Arc::new(crate::policy::AppPolicy::new(
                h.app.weak(),
                Vec::new(),
            )));
        let questions = h.transport.questions.lock().clone().expect("installed");
        let window = (std::ptr::dangling_mut::<std::ffi::c_void>() as usize).to_string();
        let tab = &h.calls_of("tab.create")[0]["key"];
        h.app.take_effects();
        let ask = |question: &str, kind: &str, key_code: u16, modifiers: Modifiers| {
            questions(&json!({
                "question": question,
                "window": window,
                "tab": tab,
                "event": { "kind": kind, "keyCode": key_code, "modifiers": modifiers }
            }))
            .and_then(|response| response.as_bool())
        };
        let ctrl = Modifiers::CONTROL;
        let shift = Modifiers::SHIFT;
        for (key, modifiers, expected) in [
            (0x52, ctrl, "reload"),
            (0x74, Modifiers::NONE, "reload"),
            (0x52, ctrl | shift, "forceReload"),
            (0x74, shift, "forceReload"),
            (0x46, ctrl, "findInPage"),
            (0x4A, ctrl, "downloads"),
            (0x0D, ctrl, "returnToPinnedUrl"),
        ] {
            assert_eq!(ask("preHandleKey", "down", key, modifiers), Some(false));
            assert!(h.app.take_effects().is_empty());
            assert_eq!(
                ask("handleKey", "down", key, modifiers),
                Some(true),
                "{expected}"
            );
            assert_eq!(ask("handleKey", "up", key, modifiers), Some(false));
            let effects = h.app.take_effects();
            let [
                ShellEffect::RunCommand {
                    window, command, ..
                },
            ] = effects.as_slice()
            else {
                panic!("expected one {expected} command, got {effects:?}");
            };
            assert_eq!((window, command.as_str()), (&h.window, expected));
        }
        for (key, modifiers) in [
            (0x43, ctrl),
            (0x52, Modifiers::NONE),
            (0x46, shift),
            (0x54, ctrl),
            (0x57, ctrl),
            (0x4C, ctrl),
            (0x7B, Modifiers::NONE),
        ] {
            assert_eq!(ask("handleKey", "down", key, modifiers), Some(false));
        }
        assert!(h.app.take_effects().is_empty());
    }

    #[test]
    fn chrome_extensions_opened_from_chrome_settings_joins_ardias_tabs_on_windows() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let _telemetry = crate::telemetry::test_client::start_isolated(true);
        let h = SlotApp::build(EngineBackend::Windows, false);
        h.slots(Vec::new());
        let settings = h.calls_of("tab.create")[0]["key"]
            .as_str()
            .expect("the first tab has a key")
            .to_owned();
        let tabs_in_window = |h: &SlotApp| {
            h.app
                .store()
                .snapshot()
                .window(h.window.as_str())
                .map_or(0, |w| w.tab_ids.len())
        };
        let before = tabs_in_window(&h);
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        h.engine_sends(
            "tab.opened",
            json!({
                "adopt": "ardiacore:71", "url": "chrome://extensions/", "foreground": true,
                "window": false, "profile": "", "opener": settings, "parent": "0", "fromClick": false
            }),
        );
        h.wait_until(|h| tabs_in_window(h) == before + 1);
        assert_eq!(
            tabs_in_window(&h),
            before + 1,
            "chrome://extensions, opened from chrome://settings, is listed in the window"
        );
        assert!(
            h.calls_of("tab.create")
                .iter()
                .any(|args| args["adopt"] == "ardiacore:71"),
            "the Windows engine moves Chromium's tab into Ardia's tab instead of closing it"
        );
        assert!(h.calls_of("tab.discard").is_empty());
        let state = h.app.store().snapshot();
        let settings_tab = state
            .tab(h.tab.as_str())
            .expect("the chrome://settings tab");
        let adopted = state
            .active_tab(h.window.as_str())
            .expect("the window shows a tab");
        assert_ne!(adopted.id, h.tab, "the adopted tab comes to the front");
        assert_eq!(
            crate::webui_pages::webui_page(&adopted.url).as_deref(),
            Some("extensions"),
            "the front tab is chrome://extensions, not {}",
            adopted.url
        );
        assert_eq!(adopted.window_id, h.window);
        assert_eq!(
            adopted.profile_id, settings_tab.profile_id,
            "it stays in the space chrome://settings was open in"
        );
        assert_eq!(adopted.opener_id.as_ref(), Some(&h.tab));
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert!(
            counts.get("linux_engine_tabs_adopted").is_none(),
            "a Windows adoption never counts as a Linux one: {counts:?}"
        );
    }

    #[test]
    fn a_tab_chromium_opens_on_its_own_joins_ardias_tabs_on_linux() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Linux, false);
        h.slots(Vec::new());
        let opener = h.calls_of("tab.create")[0]["key"]
            .as_str()
            .expect("the first tab has a key")
            .to_owned();
        let tabs_in_window = |h: &SlotApp| {
            h.app
                .store()
                .snapshot()
                .window(h.window.as_str())
                .map_or(0, |w| w.tab_ids.len())
        };
        let before = tabs_in_window(&h);
        let listed_before = h
            .app
            .store()
            .snapshot()
            .window(h.window.as_str())
            .map(|w| w.tab_ids.clone())
            .unwrap_or_default();
        h.app.take_effects();
        h.engine_sends(
            "tab.opened",
            json!({
                "adopt": "ardiacore:41", "url": "https://extension.test/welcome", "foreground": true,
                "window": false, "profile": "", "opener": opener, "parent": "0", "fromClick": false
            }),
        );
        h.wait_until(|h| tabs_in_window(h) == before + 1);
        assert_eq!(
            tabs_in_window(&h),
            before + 1,
            "the offered tab is listed in the window"
        );
        assert!(
            h.calls_of("tab.create")
                .iter()
                .any(|args| args["adopt"] == "ardiacore:41"),
            "the engine moves Chromium's tab into Ardia's tab"
        );
        let state = h.app.store().snapshot();
        let shown = state.window(h.window.as_str()).expect("window");
        let adopted = shown.active_tab().expect("an active tab").clone();
        assert!(
            !listed_before.contains(&adopted),
            "the adopted tab comes to the front"
        );
        assert!(h.calls_of("tab.discard").is_empty());

        let parent = (std::ptr::dangling_mut::<std::ffi::c_void>() as usize).to_string();
        h.engine_sends(
            "tab.opened",
            json!({
                "adopt": "ardiacore:40", "url": "chrome-extension://welcome/index.html", "foreground": true,
                "window": false, "profile": "", "opener": "", "parent": parent, "fromClick": false
            }),
        );
        h.wait_until(|h| tabs_in_window(h) == before + 2);
        assert_eq!(
            tabs_in_window(&h),
            before + 2,
            "an extension's tab with no opener joins the window whose page it landed in"
        );
        assert!(
            h.calls_of("tab.create")
                .iter()
                .any(|args| args["adopt"] == "ardiacore:40")
        );
    }

    #[test]
    fn a_new_tab_an_extension_opens_is_adopted_as_ardias_new_tab_on_linux_and_windows() {
        for backend in [EngineBackend::Linux, EngineBackend::Windows] {
            let _scope = crate::control_scope::ControlScope::isolated();
            let _telemetry = crate::telemetry::test_client::start_isolated(true);
            let h = SlotApp::build(backend, false);
            h.slots(Vec::new());
            let opener = h.calls_of("tab.create")[0]["key"]
                .as_str()
                .expect("the first tab has a key")
                .to_owned();
            let (rerouted, adopted) = match backend {
                EngineBackend::Windows => (
                    "windows_chromium_new_tabs_rerouted",
                    "windows_engine_tabs_adopted",
                ),
                _ => (
                    "linux_chromium_new_tabs_rerouted",
                    "linux_engine_tabs_adopted",
                ),
            };
            let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
            let tabs_in_window = |h: &SlotApp| {
                h.app
                    .store()
                    .snapshot()
                    .window(h.window.as_str())
                    .map_or(0, |w| w.tab_ids.len())
            };
            let front = |h: &SlotApp| {
                h.app
                    .store()
                    .snapshot()
                    .window(h.window.as_str())
                    .and_then(|w| w.active_tab().cloned())
            };
            let listed = |h: &SlotApp| {
                h.app
                    .store()
                    .snapshot()
                    .window(h.window.as_str())
                    .map(|w| w.tab_ids.clone())
                    .unwrap_or_default()
            };
            for (id, url, foreground) in [
                ("ardiacore:42", "chrome://newtab/", true),
                ("ardiacore:43", "chrome://new-tab-page/", true),
                ("ardiacore:44", "chrome://newtab/", false),
            ] {
                let before = tabs_in_window(&h);
                let rows_before = listed(&h);
                let front_before = front(&h);
                h.engine_sends(
                    "tab.opened",
                    json!({
                        "adopt": id, "url": url, "foreground": foreground,
                        "window": false, "profile": "", "opener": opener, "parent": "0", "fromClick": false
                    }),
                );
                h.wait_until(|h| tabs_in_window(h) == before + 1);
                assert_eq!(
                    tabs_in_window(&h),
                    before + 1,
                    "{backend:?}: {url} offered by an extension stays a tab, so the id it was given still exists"
                );
                assert!(
                    h.calls_of("tab.create")
                        .iter()
                        .any(|args| args["adopt"] == id),
                    "{backend:?}: {url} is moved into Ardia's tab, not closed"
                );
                assert!(
                    !h.calls_of("tab.discard").contains(&json!({ "adopt": id })),
                    "{backend:?}: {url} is never discarded"
                );
                let effects = h.app.take_effects();
                assert!(
                    !effects.iter().any(|effect| matches!(
                        effect,
                        ShellEffect::RunCommand { command, .. } if command == "newTab"
                    )),
                    "{backend:?}: no second New Tab opens beside it: {effects:?}"
                );
                let added = listed(&h)
                    .into_iter()
                    .find(|tab| !rows_before.contains(tab))
                    .expect("the adopted tab is listed");
                let (shown_url, shows_new_tab) = h
                    .app
                    .store()
                    .snapshot()
                    .tab(added.as_str())
                    .map(|tab| (tab.url.clone(), tab.shows_new_tab()))
                    .expect("the adopted tab has a row");
                assert!(
                    shows_new_tab,
                    "{backend:?}: {url} is listed as Ardia's New Tab, not {shown_url}"
                );
                if foreground {
                    assert_ne!(
                        front(&h),
                        front_before,
                        "{backend:?}: {url} comes to the front"
                    );
                } else {
                    assert_eq!(
                        front(&h),
                        front_before,
                        "{backend:?}: {url} opened behind stays behind"
                    );
                }
            }
            assert!(
                h.app.bridge.lock().new_tab_offers.is_empty(),
                "{backend:?}: every adopted New Tab page was listed"
            );
            let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
            assert_eq!(
                counts.get(rerouted).and_then(Value::as_u64),
                Some(3),
                "{backend:?}: each adopted New Tab counts once as rerouted"
            );
            assert_eq!(
                counts.get(adopted).and_then(Value::as_u64),
                None,
                "{backend:?}: a New Tab is not also counted as an ordinary adopted tab"
            );
        }
    }

    #[test]
    fn an_adopted_new_tab_stays_ardias_new_tab_under_every_chromium_spelling_and_a_resync() {
        for backend in [EngineBackend::Linux, EngineBackend::Windows] {
            let _scope = crate::control_scope::ControlScope::isolated();
            let h = SlotApp::build(backend, false);
            h.slots(Vec::new());
            let opener = h.calls_of("tab.create")[0]["key"]
                .as_str()
                .expect("the first tab has a key")
                .to_owned();
            let listed = |h: &SlotApp| {
                h.app
                    .store()
                    .snapshot()
                    .window(h.window.as_str())
                    .map(|w| w.tab_ids.clone())
                    .unwrap_or_default()
            };
            let before = listed(&h);
            h.engine_sends(
                "tab.opened",
                json!({
                    "adopt": "ardiacore:45", "url": "chrome://newtab/", "foreground": false,
                    "window": false, "profile": "", "opener": opener, "parent": "0", "fromClick": false
                }),
            );
            h.wait_until(|h| listed(h).len() == before.len() + 1);
            let tab = listed(&h)
                .into_iter()
                .find(|tab| !before.contains(tab))
                .expect("the adopted tab is listed");
            let key = h
                .calls_of("tab.create")
                .iter()
                .find(|args| args["adopt"] == "ardiacore:45")
                .and_then(|args| args["key"].as_str().map(str::to_owned))
                .expect("the adoption names its key");
            let shows_new_tab = |h: &SlotApp| {
                h.app.shows_engine_new_tab(&tab)
                    && h.app
                        .store()
                        .snapshot()
                        .tab(tab.as_str())
                        .is_some_and(|listed| listed.shows_new_tab())
            };
            assert!(
                shows_new_tab(&h),
                "{backend:?}: the adopted tab lands as Ardia's New Tab"
            );
            let navigation = |url: &str| {
                json!({
                    "key": key, "name": "navigation",
                    "data": { "url": url, "committedUrl": url, "title": "New Tab" }
                })
            };
            h.engine_sends("tab", navigation("chrome://new-tab-page/"));
            assert!(
                shows_new_tab(&h),
                "{backend:?}: Chromium naming its New Tab page chrome://new-tab-page keeps Ardia's New Tab"
            );
            h.app.resync();
            h.pump_all();
            assert!(
                shows_new_tab(&h),
                "{backend:?}: a resync while Chromium says chrome://new-tab-page keeps Ardia's New Tab"
            );
            h.engine_sends("tab", navigation("https://left.test/"));
            assert!(
                !h.app.shows_engine_new_tab(&tab),
                "{backend:?}: a real page still leaves the New Tab"
            );
            assert_eq!(
                h.app
                    .store()
                    .snapshot()
                    .tab(tab.as_str())
                    .map(|listed| listed.url.clone()),
                Some("https://left.test/".to_owned())
            );
            h.engine_sends("tab", navigation("chrome://new-tab-page/"));
            assert!(
                shows_new_tab(&h),
                "{backend:?}: going back to Chromium's chrome://new-tab-page entry returns to Ardia's New Tab"
            );
        }
    }

    #[test]
    fn a_new_tab_an_extension_navigates_before_it_joins_keeps_its_page() {
        for backend in [EngineBackend::Linux, EngineBackend::Windows] {
            let _scope = crate::control_scope::ControlScope::isolated();
            let h = SlotApp::build(backend, true);
            let parent = (std::ptr::dangling_mut::<std::ffi::c_void>() as usize).to_string();
            let listed = |h: &SlotApp| {
                h.app
                    .store()
                    .snapshot()
                    .window(h.window.as_str())
                    .map(|w| w.tab_ids.clone())
                    .unwrap_or_default()
            };
            let before = listed(&h);
            h.engine_sends(
                "tab.opened",
                json!({
                    "adopt": "ardiacore:62", "url": "chrome://newtab/", "foreground": true,
                    "window": false, "profile": "", "opener": "", "parent": parent, "fromClick": false
                }),
            );
            let held = h
                .transport
                .held_creates
                .lock()
                .pop()
                .expect("the adoption waits on Chromium");
            let key = h
                .calls_of("tab.create")
                .iter()
                .find(|args| args["adopt"] == "ardiacore:62")
                .and_then(|args| args["key"].as_str().map(str::to_owned))
                .expect("the adoption names its key");
            h.engine_sends(
                "tab",
                json!({
                    "key": key, "name": "navigation",
                    "data": {
                        "url": "https://picked.test/", "committedUrl": "https://picked.test/",
                        "title": "Picked"
                    }
                }),
            );
            held(Ok(json!({ "tab": 78 })));
            h.pump_all();
            h.wait_until(|h| listed(h).len() == before.len() + 1);
            let tab = listed(&h)
                .into_iter()
                .find(|tab| !before.contains(tab))
                .expect("the adopted tab is listed");
            assert_eq!(
                h.app
                    .store()
                    .snapshot()
                    .tab(tab.as_str())
                    .map(|listed| listed.url.clone()),
                Some("https://picked.test/".to_owned()),
                "{backend:?}: a New Tab the extension already navigated keeps its page"
            );
            assert!(
                !h.app.shows_engine_new_tab(&tab),
                "{backend:?}: it isn't taken over as Ardia's New Tab"
            );
            assert!(h.app.bridge.lock().new_tab_offers.is_empty());
        }
    }

    fn adopt_offer_into(h: &SlotApp, id: &str, url: &str, from_page: bool) -> (TabId, String) {
        let opener = if from_page {
            h.calls_of("tab.create")[0]["key"]
                .as_str()
                .expect("the first tab has a key")
                .to_owned()
        } else {
            String::new()
        };
        let listed = |h: &SlotApp| {
            h.app
                .store()
                .snapshot()
                .window(h.window.as_str())
                .map(|w| w.tab_ids.clone())
                .unwrap_or_default()
        };
        let before = listed(h);
        h.engine_sends(
            "tab.opened",
            json!({
                "adopt": id, "url": url, "foreground": false,
                "window": false, "profile": "", "opener": opener, "parent": "0", "fromClick": false
            }),
        );
        h.wait_until(|h| listed(h).len() == before.len() + 1);
        let tab = listed(h)
            .into_iter()
            .find(|tab| !before.contains(tab))
            .expect("the adopted tab is listed");
        let key = h
            .calls_of("tab.create")
            .iter()
            .find(|args| args["adopt"] == id)
            .and_then(|args| args["key"].as_str().map(str::to_owned))
            .expect("the adoption names its key");
        (tab, key)
    }

    #[test]
    fn back_from_an_internal_page_never_reveals_chromiums_new_tab_page() {
        for backend in [EngineBackend::Linux, EngineBackend::Windows] {
            let _scope = crate::control_scope::ControlScope::isolated();
            let h = SlotApp::build(backend, false);
            h.slots(Vec::new());
            let (tab, _) = adopt_offer_into(&h, "ardiacore:63", "chrome://new-tab-page/", true);
            assert!(h.app.shows_engine_new_tab(&tab));
            h.app.show_internal_page(
                &tab,
                &ardia_ui::InternalPage::History {
                    query: String::new(),
                },
            );
            let can_go_back = |h: &SlotApp| {
                h.app
                    .store()
                    .snapshot()
                    .tab(tab.as_str())
                    .is_some_and(|listed| listed.live.can_go_back)
            };
            assert!(
                !can_go_back(&h),
                "{backend:?}: Chromium's New Tab page isn't a page under History"
            );
            h.app.back_from_internal_page(&tab);
            let shown = h
                .app
                .store()
                .snapshot()
                .tab(tab.as_str())
                .map(|listed| listed.url.clone())
                .unwrap_or_default();
            assert_ne!(
                shown, "chrome://new-tab-page/",
                "{backend:?}: Back never lists Chromium's own New Tab page"
            );
        }
    }

    #[test]
    fn a_new_tab_event_the_tab_already_left_never_loads_the_new_tab_home() {
        for backend in [EngineBackend::Linux, EngineBackend::Windows] {
            let _scope = crate::control_scope::ControlScope::isolated();
            let h = SlotApp::build(backend, false);
            h.slots(Vec::new());
            h.app
                .dispatch_action(Action::UpdateSettings {
                    patch: ardia_state::settings::SettingsPatch::new()
                        .set("newTabOpens", "page")
                        .set("newTabUrl", "https://home.example/"),
                    from_sync: false,
                })
                .expect("saved");
            h.pump_all();
            let (tab, key) = adopt_offer_into(&h, "ardiacore:64", "", false);
            assert!(!h.app.shows_engine_new_tab(&tab));
            let sink = h
                .transport
                .sink
                .lock()
                .clone()
                .expect("the engine took a sink");
            for url in ["chrome://new-tab-page/", "https://picked.test/"] {
                let navigation = json!({
                    "key": key, "name": "navigation",
                    "data": { "url": url, "committedUrl": url, "title": "" }
                });
                sink(
                    "tab",
                    ardia_engine::desktop::HostPayload::Json(&navigation.to_string()),
                );
            }
            h.pump_all();
            let home_loads = h
                .transport
                .calls
                .lock()
                .iter()
                .filter(|(_, args)| args.to_string().contains("home.example"))
                .count();
            assert_eq!(
                home_loads, 0,
                "{backend:?}: a New Tab the tab already left doesn't load the New Tab home over its page"
            );
            assert_eq!(
                h.app
                    .store()
                    .snapshot()
                    .tab(tab.as_str())
                    .map(|listed| listed.url.clone()),
                Some("https://picked.test/".to_owned())
            );
        }
    }

    #[test]
    fn an_extension_tab_adopted_where_it_opened_keeps_its_id_and_browser_until_it_moves() {
        for backend in [EngineBackend::Linux, EngineBackend::Windows] {
            for (offer, url) in [
                ("ardiacore:9001", "https://extension.test/"),
                ("ardiacore:9002", "chrome://newtab/"),
            ] {
                let _scope = crate::control_scope::ControlScope::isolated();
                let h = SlotApp::build(backend, false);
                h.transport.speaks_v2.store(true, Ordering::Relaxed);
                h.slots(Vec::new());
                let home = std::ptr::dangling_mut::<std::ffi::c_void>() as usize as u64;
                let offered_id = offer
                    .strip_prefix("ardiacore:")
                    .and_then(|id| id.parse::<u64>().ok())
                    .expect("an offer names Chromium's tab id");
                let listed = |h: &SlotApp| {
                    h.app
                        .store()
                        .snapshot()
                        .window(h.window.as_str())
                        .map(|w| w.tab_ids.clone())
                        .unwrap_or_default()
                };
                let creates = |h: &SlotApp| -> Vec<(Value, u64)> {
                    let calls = h.transport.calls.lock().clone();
                    let windows = h.transport.call_windows.lock().clone();
                    calls
                        .into_iter()
                        .zip(windows)
                        .filter(|((verb, _), _)| verb == "tab.create")
                        .map(|((_, args), window)| (args, window))
                        .collect()
                };
                let before = listed(&h);
                h.engine_sends(
                    "tab.opened",
                    json!({
                        "adopt": offer, "url": url, "foreground": false,
                        "window": false, "profile": "", "opener": "",
                        "parent": home.to_string(), "fromClick": false
                    }),
                );
                let tab = listed(&h)
                    .into_iter()
                    .find(|tab| !before.contains(tab))
                    .unwrap_or_else(|| {
                        panic!("{backend:?}: {url} an extension opened is listed in the window it opened in")
                    });
                let adoptions: Vec<(Value, u64)> = creates(&h)
                    .into_iter()
                    .filter(|(args, _)| args["adopt"] == offer)
                    .collect();
                assert_eq!(
                    adoptions.len(),
                    1,
                    "{backend:?}: {url} is adopted once: {adoptions:?}"
                );
                let (adoption, adopted_in) = &adoptions[0];
                assert_eq!(
                    *adopted_in, home,
                    "{backend:?}: {url} is adopted by the Browser of the window it opened in"
                );
                let key = adoption["key"]
                    .as_str()
                    .expect("the adoption names its key")
                    .to_owned();
                assert!(
                    !h.calls_of("tab.discard")
                        .contains(&json!({ "adopt": offer })),
                    "{backend:?}: {url} is never discarded, so the extension's id stays valid"
                );
                let engine_tab = h.app.engine_tab(&tab).expect("the adopted tab is bound");
                let engine_id = |h: &SlotApp| {
                    let bound = h.app.engine_tab(&tab)?;
                    let info = h.app.engine()?.tab_info(bound).ok()?;
                    Some((bound, u64::try_from(info.tab_id).ok()?))
                };
                assert_eq!(
                    engine_id(&h),
                    Some((engine_tab, offered_id)),
                    "{backend:?}: {url} keeps the tab id Chromium gave the extension"
                );

                h.engine_sends(
                    "bridge",
                    json!({
                        "event": "devToolsChanged", "key": key,
                        "windowHandle": home.to_string(), "open": true
                    }),
                );
                assert!(
                    h.app.devtools_open(&tab),
                    "{backend:?}: {url} reports its DevTools open"
                );
                let view_asks = |h: &SlotApp| {
                    h.transport
                        .calls
                        .lock()
                        .iter()
                        .filter(|(verb, args)| verb == "tab.op" && args["op"] == "nativeView")
                        .count()
                };
                let views = |h: &SlotApp| {
                    let views = h.app.tab_views(&tab).expect("the adopted tab has views");
                    (views.page_view, views.devtools_view)
                };
                let (page, devtools) = views(&h);
                let page = page.expect("the adopted tab hands out its page view");
                let devtools = devtools.expect("the adopted tab hands out its DevTools view");
                for _ in 0..3 {
                    h.slots(Vec::new());
                    h.pump_all();
                }
                let asked = view_asks(&h);
                assert_eq!(
                    views(&h),
                    (Some(page), Some(devtools)),
                    "{backend:?}: {url} keeps its cached views while it stays in its window"
                );
                assert_eq!(view_asks(&h), asked);
                let rehomed: Vec<(Value, u64)> = creates(&h)
                    .into_iter()
                    .filter(|(args, _)| args["key"] == key.as_str() && args["adopt"] != offer)
                    .collect();
                assert!(
                    rehomed.is_empty(),
                    "{backend:?}: {url} never moves out of the Browser it was adopted into: {rehomed:?}"
                );
                assert_eq!(engine_id(&h), Some((engine_tab, offered_id)));

                let other = h
                    .app
                    .dispatch_action(Action::OpenWindow {
                        kind: WindowKind::Main,
                        profile: None,
                        url: None,
                        frame: None,
                    })
                    .unwrap()
                    .window
                    .expect("a second window");
                let other_native = 0x80_u64;
                h.app.attach_app_window(
                    &other,
                    NativeWindowHandle(other_native as usize as *mut std::ffi::c_void),
                    h.frame,
                );
                h.app
                    .dispatch_action(Action::MoveTab {
                        tab: tab.clone(),
                        window: other.clone(),
                        index: 0,
                    })
                    .unwrap();
                h.pump_all();
                assert_eq!(
                    h.app
                        .store()
                        .snapshot()
                        .tab(tab.as_str())
                        .map(|t| t.window_id.clone()),
                    Some(other)
                );
                assert!(
                    creates(&h).iter().any(
                        |(args, window)| args["key"] == key.as_str() && *window == other_native
                    ),
                    "{backend:?}: {url} moved to another window is placed in that window's Browser"
                );
                assert_eq!(
                    engine_id(&h),
                    Some((engine_tab, offered_id)),
                    "{backend:?}: {url} keeps its id across a move"
                );
                let (moved_page, moved_devtools) = views(&h);
                assert_eq!(
                    view_asks(&h),
                    asked + 2,
                    "{backend:?}: {url} moved to another window asks for its page and DevTools views again"
                );
                assert_ne!(moved_page, Some(page));
                assert_ne!(moved_devtools, Some(devtools));
            }
        }
    }

    #[test]
    fn a_tab_moved_to_another_window_asks_for_its_page_view_again() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Linux, false);
        h.transport.speaks_v2.store(true, Ordering::Relaxed);
        h.pump_all();
        let view_asks = |h: &SlotApp| {
            h.transport
                .calls
                .lock()
                .iter()
                .filter(|(verb, args)| verb == "tab.op" && args["op"] == "nativeView")
                .count()
        };
        let first = h
            .app
            .tab_views(&h.tab)
            .and_then(|views| views.page_view)
            .expect("the tab hands out its page view");
        let asked = view_asks(&h);
        assert_eq!(
            h.app.tab_views(&h.tab).and_then(|views| views.page_view),
            Some(first),
            "the page view is cached while the tab stays"
        );
        assert_eq!(view_asks(&h), asked);
        let other = h
            .app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .expect("a second window");
        h.app.attach_app_window(
            &other,
            NativeWindowHandle(0x80 as *mut std::ffi::c_void),
            h.frame,
        );
        h.app
            .dispatch_action(Action::MoveTab {
                tab: h.tab.clone(),
                window: other.clone(),
                index: 0,
            })
            .unwrap();
        h.pump_all();
        assert_eq!(
            h.app
                .store()
                .snapshot()
                .tab(h.tab.as_str())
                .map(|t| t.window_id.clone()),
            Some(other)
        );
        let moved = h
            .app
            .tab_views(&h.tab)
            .and_then(|views| views.page_view)
            .expect("the moved tab hands out its page view");
        assert_eq!(
            view_asks(&h),
            asked + 1,
            "the engine may have given the moved tab a new Browser, so its view is asked for again"
        );
        assert_ne!(moved, first);
    }

    #[test]
    fn a_page_view_chromium_destroyed_is_never_handed_out_again() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Linux, false);
        h.transport.speaks_v2.store(true, Ordering::Relaxed);
        h.pump_all();
        let page = |h: &SlotApp| {
            h.app
                .tab_views(&h.tab)
                .and_then(|views| views.page_view)
                .expect("the tab hands out its page view")
        };
        let first = page(&h);
        h.app
            .forget_gone_view(ardia_engine::NativeViewHandle(std::ptr::dangling_mut()));
        assert_eq!(page(&h), first, "another page's end leaves this one alone");
        h.app.forget_gone_view(first);
        let second = page(&h);
        assert_ne!(second, first, "the freed address is never attached again");
        assert_eq!(page(&h), second);
    }

    #[test]
    fn a_page_destroyed_while_views_are_in_use_is_forgotten_before_any_view_is_handed_out() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Linux, false);
        h.transport.speaks_v2.store(true, Ordering::Relaxed);
        h.pump_all();
        let page = |h: &SlotApp| {
            h.app
                .tab_views(&h.tab)
                .and_then(|views| views.page_view)
                .expect("the tab hands out its page view")
        };
        let engine_tab = h.app.engine_tab(&h.tab).expect("the tab has a page");
        let side = h.app.side().expect("the engine started");
        let first = page(&h);
        {
            let _reading = side.borrow();
            h.app.forget_gone_view(first);
            assert_eq!(
                h.app.held_page_view(engine_tab),
                None,
                "a destroyed page isn't handed out even while the views are in use"
            );
        }
        let second = page(&h);
        assert_ne!(second, first);
        {
            let _writing = side.borrow_mut();
            h.app.forget_gone_view(second);
        }
        h.app
            .keep_page_view(engine_tab, ardia_engine::NativeView::borrowed(second));
        assert_eq!(
            page(&h),
            second,
            "a new page at the freed address outlives the old page's notice"
        );
    }

    #[test]
    fn an_adopted_tab_counts_only_once_chromium_has_moved_it() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let _telemetry = crate::telemetry::test_client::start_isolated(true);
        let h = SlotApp::build(EngineBackend::Linux, true);
        let parent = (std::ptr::dangling_mut::<std::ffi::c_void>() as usize).to_string();
        let adopted = || {
            ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
                .get("linux_engine_tabs_adopted")
                .and_then(Value::as_u64)
                .unwrap_or(0)
        };
        let offer = |id: &str| {
            json!({
                "adopt": id, "url": "https://adopted.test/", "foreground": true,
                "window": false, "profile": "", "opener": "", "parent": parent, "fromClick": false
            })
        };
        let _ = adopted();
        h.engine_sends("tab.opened", offer("ardiacore:60"));
        let held = h
            .transport
            .held_creates
            .lock()
            .pop()
            .expect("the adoption waits on Chromium");
        held(Ok(json!({ "error": "no such offered tab" })));
        h.pump_all();
        assert_eq!(adopted(), 0, "a tab Chromium couldn't move isn't counted");
        assert!(h.app.bridge.lock().adopting_offers.is_empty());

        h.engine_sends("tab.opened", offer("ardiacore:61"));
        let held = h
            .transport
            .held_creates
            .lock()
            .pop()
            .expect("the adoption waits on Chromium");
        held(Ok(json!({ "tab": 77 })));
        h.pump_all();
        assert_eq!(adopted(), 1);
        assert!(h.app.bridge.lock().adopting_offers.is_empty());
    }

    #[test]
    fn an_offer_from_an_unusable_window_goes_to_a_window_of_its_own_profile() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Linux, false);
        let state = h.app.store().snapshot();
        let main_profile = state
            .window(h.window.as_str())
            .expect("main window")
            .profile_id
            .clone();
        let main_engine = h.app.engine_window(&h.window).expect("attached");
        let private = h
            .app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .expect("incognito window");
        h.app.attach_app_window(
            &private,
            NativeWindowHandle(0x40 as *mut std::ffi::c_void),
            h.frame,
        );
        let private_engine = h.app.engine_window(&private).expect("attached");
        let private_profile = h
            .app
            .store()
            .snapshot()
            .window(private.as_str())
            .expect("incognito window")
            .profile_id
            .clone();
        let private_engine_profile = EngineProfileId::from_raw(900).unwrap();
        h.app
            .bridge
            .lock()
            .profiles
            .insert(private_profile.clone(), private_engine_profile);
        let gone = EngineWindowId::from_raw(9_999).unwrap();
        let private_offer = ardia_engine::TabOffer {
            id: "ardiacore:50".into(),
            url: "https://private.test/".into(),
            foreground: true,
            profile_id: Some(private_engine_profile),
            window: Some(gone),
            ..Default::default()
        };
        assert_eq!(
            h.app.window_for_offer(&private_offer),
            Some((private_engine, private.clone())),
            "a private page's tab never lands in a regular window"
        );
        assert_eq!(
            h.app.window_for_new_tab_offer(&private_offer),
            Some(private.clone())
        );
        let private_from_main = ardia_engine::TabOffer {
            window: Some(main_engine),
            ..private_offer.clone()
        };
        assert_eq!(
            h.app.window_for_offer(&private_from_main),
            Some((private_engine, private.clone())),
            "a private page's tab goes to its Incognito window even when Chromium offered it from a regular one"
        );
        let regular_offer = ardia_engine::TabOffer {
            profile_id: h.app.bridge.lock().profiles.engine_of(&main_profile),
            window: None,
            ..private_offer.clone()
        };
        assert_eq!(
            h.app.window_for_offer(&regular_offer),
            Some((main_engine, h.window.clone()))
        );

        let little = h
            .app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::LittleArdia,
                profile: None,
                url: Some("https://little.test/".into()),
                frame: None,
            })
            .unwrap()
            .window
            .expect("Little Ardia");
        h.app.attach_app_window(
            &little,
            NativeWindowHandle(0x80 as *mut std::ffi::c_void),
            h.frame,
        );
        let little_engine = h.app.engine_window(&little).expect("attached");
        let from_little = ardia_engine::TabOffer {
            window: Some(little_engine),
            ..regular_offer.clone()
        };
        assert_eq!(
            h.app.window_for_offer(&from_little),
            Some((little_engine, little.clone())),
            "a link a Little Ardia page opens stays with Little Ardia's own routing"
        );
        assert_eq!(
            h.app.window_for_new_tab_offer(&from_little),
            Some(h.window.clone()),
            "Chromium's New Tab page from Little Ardia opens Ardia's New Tab in a browser window"
        );
        h.app
            .dispatch_action(Action::CloseWindow { window: private })
            .unwrap();
        h.pump_all();
        let private_gone = ardia_engine::TabOffer {
            window: None,
            ..private_offer
        };
        assert_eq!(
            h.app.window_for_new_tab_offer(&private_gone),
            None,
            "a private New Tab page never becomes a regular window's New Tab"
        );
        h.app
            .bridge
            .lock()
            .profiles
            .insert(private_profile, private_engine_profile);
        let private_in_main = ardia_engine::TabOffer {
            window: Some(main_engine),
            ..private_gone
        };
        assert_eq!(
            h.app.window_for_new_tab_offer(&private_in_main),
            None,
            "a private page sheltered in a regular window still never opens a regular New Tab"
        );
        assert_eq!(
            h.app.window_for_offer(&private_in_main),
            None,
            "with no Incognito window attached, a private page's tab is refused, never parked in a regular window"
        );
        h.app
            .dispatch_action(Action::CloseWindow {
                window: h.window.clone(),
            })
            .unwrap();
        let other_private = h
            .app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .expect("incognito window");
        h.app.attach_app_window(
            &other_private,
            NativeWindowHandle(0x100 as *mut std::ffi::c_void),
            h.frame,
        );
        h.pump_all();
        let only_little = ardia_engine::TabOffer {
            window: None,
            ..regular_offer
        };
        assert_eq!(
            h.app.window_for_offer(&only_little),
            Some((little_engine, little)),
            "a regular page's tab joins Little Ardia, never an Incognito window"
        );
        assert_eq!(h.app.window_for_new_tab_offer(&only_little), None);
    }

    fn open_window(h: &SlotApp, kind: WindowKind, profile: Option<ProfileId>) -> WindowId {
        h.app
            .dispatch_action(Action::OpenWindow {
                kind,
                profile,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .expect("a window")
    }

    fn attach_window(h: &SlotApp, window: &WindowId, handle: usize) -> EngineWindowId {
        h.app.attach_app_window(
            window,
            NativeWindowHandle(handle as *mut std::ffi::c_void),
            h.frame,
        );
        h.app.engine_window(window).expect("attached")
    }

    fn bring_to_front(h: &SlotApp, window: &WindowId) {
        h.app
            .dispatch_action(Action::FocusWindow {
                window: window.clone(),
            })
            .unwrap();
        assert_eq!(h.app.store().snapshot().focus_order.first(), Some(window));
    }

    #[test]
    fn a_new_tab_offer_passes_over_a_main_window_still_attaching() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Linux, false);
        h.slots(Vec::new());
        let main_engine = h.app.engine_window(&h.window).expect("attached");
        let little = open_window(&h, WindowKind::LittleArdia, None);
        let little_engine = attach_window(&h, &little, 0x80);
        let attaching = open_window(&h, WindowKind::Main, None);
        assert_eq!(h.app.engine_window(&attaching), None);
        let from = |window: Option<EngineWindowId>| ardia_engine::TabOffer {
            id: "ardiacore:80".into(),
            url: "chrome://newtab/".into(),
            foreground: true,
            window,
            ..Default::default()
        };
        for front in [&h.window, &little, &attaching] {
            bring_to_front(&h, front);
            for source in [Some(little_engine), Some(main_engine), None] {
                assert_eq!(
                    h.app.window_for_new_tab_offer(&from(source)),
                    Some(h.window.clone()),
                    "with {front} in front, a New Tab offered from {source:?} opens in the attached window"
                );
            }
        }

        let tabs_in = |window: &WindowId| {
            h.app
                .store()
                .snapshot()
                .window(window.as_str())
                .map_or(0, |shown| shown.tab_ids.len())
        };
        let (before, attaching_before) = (tabs_in(&h.window), tabs_in(&attaching));
        let offered = |id: &str| {
            json!({
                "adopt": id, "url": "chrome://newtab/", "foreground": true, "window": false,
                "profile": "", "opener": "", "parent": 0x80.to_string(), "fromClick": false
            })
        };
        h.engine_sends("tab.opened", offered("ardiacore:81"));
        h.wait_until(|_| tabs_in(&h.window) == before + 1);
        assert_eq!(tabs_in(&h.window), before + 1);
        assert_eq!(tabs_in(&attaching), attaching_before);
        assert!(h.calls_of("tab.discard").is_empty());

        bring_to_front(&h, &attaching);
        attach_window(&h, &attaching, 0x100);
        assert_eq!(
            h.app.window_for_new_tab_offer(&from(Some(little_engine))),
            Some(attaching.clone()),
            "once attached, the front window takes the New Tab"
        );

        {
            let mut bridge = h.app.bridge.lock();
            bridge.windows.remove_left(&h.window);
            bridge.windows.remove_left(&attaching);
        }
        assert_eq!(
            h.app.window_for_new_tab_offer(&from(Some(little_engine))),
            None,
            "with no Main window attached, the offer has nowhere to go"
        );
        h.engine_sends("tab.opened", offered("ardiacore:82"));
        assert_eq!(h.calls_of("tab.discard").len(), 1);
    }

    #[test]
    fn a_private_offer_passes_over_an_attaching_incognito_window_and_never_turns_regular() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Linux, false);
        let private_engine_profile = EngineProfileId::from_raw(900).unwrap();
        let private = open_window(&h, WindowKind::Incognito, None);
        let private_engine = attach_window(&h, &private, 0x40);
        let attaching = open_window(&h, WindowKind::Incognito, None);
        bring_to_front(&h, &h.window);
        bring_to_front(&h, &attaching);
        for window in [&private, &attaching] {
            let profile = h
                .app
                .store()
                .snapshot()
                .window(window.as_str())
                .expect("incognito window")
                .profile_id
                .clone();
            h.app
                .bridge
                .lock()
                .profiles
                .insert(profile, private_engine_profile);
        }
        let offer = ardia_engine::TabOffer {
            id: "ardiacore:83".into(),
            url: "chrome://newtab/".into(),
            foreground: true,
            profile_id: Some(private_engine_profile),
            ..Default::default()
        };
        assert_eq!(
            h.app.window_for_new_tab_offer(&offer),
            Some(private.clone())
        );
        assert_eq!(
            h.app.window_for_offer(&offer),
            Some((private_engine, private.clone())),
            "a private link reaches the attached Incognito window too"
        );

        let regular = ardia_engine::TabOffer {
            profile_id: None,
            ..offer.clone()
        };
        h.app.bridge.lock().windows.remove_left(&private);
        assert_eq!(
            h.app.window_for_new_tab_offer(&offer),
            None,
            "a private New Tab never lands in the attached regular window"
        );
        assert_eq!(h.app.window_for_offer(&offer), None);

        {
            let mut bridge = h.app.bridge.lock();
            bridge.windows.remove_left(&h.window);
            bridge.windows.insert(private, private_engine);
        }
        assert_eq!(
            h.app.window_for_new_tab_offer(&regular),
            None,
            "a regular New Tab never lands in the attached Incognito window"
        );
    }

    #[test]
    fn a_new_tab_offer_stays_with_its_own_profile_while_the_newest_window_attaches() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Linux, false);
        let work = h
            .app
            .dispatch_action(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .expect("a profile");
        let work_window = open_window(&h, WindowKind::Main, Some(work.clone()));
        attach_window(&h, &work_window, 0x40);
        let attaching = open_window(&h, WindowKind::Main, Some(work.clone()));
        let work_engine_profile = EngineProfileId::from_raw(901).unwrap();
        bring_to_front(&h, &attaching);
        bring_to_front(&h, &h.window);
        h.app
            .bridge
            .lock()
            .profiles
            .insert(work, work_engine_profile);
        let offer = ardia_engine::TabOffer {
            id: "ardiacore:84".into(),
            url: "chrome://newtab/".into(),
            foreground: true,
            profile_id: Some(work_engine_profile),
            ..Default::default()
        };
        assert_eq!(
            h.app.window_for_new_tab_offer(&offer),
            Some(work_window.clone()),
            "an attached window of the offer's profile wins over another profile's front window"
        );
        h.app.bridge.lock().windows.remove_left(&work_window);
        assert_eq!(
            h.app.window_for_new_tab_offer(&offer),
            Some(h.window.clone()),
            "with none of its own attached, a regular New Tab still opens in a regular window"
        );
    }

    #[test]
    fn a_new_tab_offer_passes_over_a_main_window_that_is_closing() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let h = SlotApp::build(EngineBackend::Linux, false);
        let closing = open_window(&h, WindowKind::Main, None);
        let closing_engine = attach_window(&h, &closing, 0x40);
        bring_to_front(&h, &closing);
        let offer = ardia_engine::TabOffer {
            id: "ardiacore:85".into(),
            url: "chrome://newtab/".into(),
            foreground: true,
            ..Default::default()
        };
        assert_eq!(h.app.window_for_new_tab_offer(&offer), Some(closing));
        h.app.engine_window_closing(closing_engine);
        assert_eq!(
            h.app.window_for_new_tab_offer(&offer),
            Some(h.window.clone())
        );
        h.app.bridge.lock().windows.remove_left(&h.window);
        assert_eq!(
            h.app.window_for_new_tab_offer(&offer),
            None,
            "a closing window takes no New Tab even when it is the only one"
        );
    }

    #[test]
    fn desktop_page_slots_holes_retries_and_deferred_open() {
        let h = SlotApp::build(EngineBackend::Windows, false);
        let menu = PageHole::new(Rect::new(300.0, 200.0, 240.0, 320.0), 12.0);
        let moved = PageHole::new(Rect::new(320.0, 220.0, 240.0, 320.0), 12.0);
        h.slots(Vec::new());
        assert_eq!(h.show_calls().len(), 1);
        h.slots(vec![menu]);
        let shows = h.show_calls();
        assert_eq!(shows.len(), 2);
        assert_eq!(
            shows[1]["holes"],
            json!([[300.0, 200.0, 240.0, 320.0, 12.0]])
        );
        assert_eq!(shows[1]["width"], json!(700.0));
        h.slots(vec![menu]);
        assert_eq!(h.show_calls().len(), 2);

        h.fail_next_show("hole update failed");
        h.slots(vec![moved]);
        assert_eq!(h.show_calls().len(), 3);
        assert!(h.has_retry());
        h.wait_until(|s| s.show_calls().len() >= 4);
        let shows = h.show_calls();
        assert_eq!(shows.len(), 4);
        assert_eq!(
            shows[3]["holes"],
            json!([[320.0, 220.0, 240.0, 320.0, 12.0]])
        );
        assert!(!h.has_retry());

        h.fail_next_show("applied without acknowledgment");
        h.slots(vec![menu]);
        assert_eq!(h.show_calls().len(), 5);
        h.slots(Vec::new());
        let shows = h.show_calls();
        assert_eq!(shows.len(), 6);
        assert!(shows[5].get("holes").is_none() && shows[5]["visible"] == json!(true));

        let h = SlotApp::build(EngineBackend::Linux, false);
        h.slots(Vec::new());
        assert_eq!(h.show_calls().len(), 1);
        h.slots(vec![menu]);
        let shows = h.show_calls();
        assert_eq!(
            shows.len(),
            2,
            "a menu over a Linux page is cut out of the page's X window"
        );
        assert_eq!(
            shows[1]["holes"],
            json!([[300.0, 200.0, 240.0, 320.0, 12.0]])
        );
        assert!(h.app.bridge.lock().page_holes.contains_key(&h.window));
        h.slots(Vec::new());
        let shows = h.show_calls();
        assert_eq!(
            shows.len(),
            3,
            "closing the menu gives the page back its shape"
        );
        assert!(shows[2].get("holes").is_none());
        assert!(!h.app.bridge.lock().page_holes.contains_key(&h.window));

        let h = SlotApp::build(EngineBackend::Linux, false);
        h.slots(Vec::new());
        assert_eq!(
            (
                h.show_calls().len(),
                h.show_calls()[0]["visible"].clone(),
                h.show_calls()[0]["width"].clone()
            ),
            (1, json!(true), json!(700.0))
        );
        h.fail_next_show("hide applied without ack");
        h.slots_at(None, Vec::new());
        assert_eq!(
            (h.show_calls().len(), h.show_calls()[1]["visible"].clone()),
            (2, json!(false))
        );
        assert!(!h.app.bridge.lock().engine_active.contains_key(&h.window));
        h.slots(Vec::new());
        assert_eq!(
            (
                h.show_calls().len(),
                h.show_calls()[2]["visible"].clone(),
                h.show_calls()[2]["width"].clone()
            ),
            (3, json!(true), json!(700.0))
        );
        assert!(h.app.bridge.lock().engine_active.contains_key(&h.window));

        h.fail_next_show("temporary resize failure");
        h.slots_at(Some(Rect::new(240.0, 45.0, 820.0, 610.0)), Vec::new());
        assert_eq!(
            (h.show_calls().len(), h.show_calls()[3]["width"].clone()),
            (4, json!(820.0))
        );
        assert!(h.has_retry());
        h.wait_until(|s| s.show_calls().len() >= 5);
        assert_eq!(
            (h.show_calls().len(), h.show_calls()[4]["width"].clone()),
            (5, json!(820.0))
        );
        assert!(!h.has_retry());

        for _ in 0..(PAGE_SLOT_ATTEMPTS + 2) {
            h.fail_next_show("persistent failure");
        }
        h.slots_at(Some(Rect::new(240.0, 45.0, 900.0, 640.0)), Vec::new());
        h.wait_until(|s| !s.has_retry());
        assert!(!h.has_retry());
        let shown_before_quit = 5 + usize::try_from(PAGE_SLOT_ATTEMPTS).unwrap();
        assert_eq!(h.show_calls().len(), shown_before_quit);

        h.transport.fail_shows.lock().clear();
        h.fail_next_show("failure while quitting");
        h.slots_at(Some(Rect::new(240.0, 45.0, 760.0, 600.0)), Vec::new());
        assert!(h.has_retry());
        h.app.shutting_down.store(true, Ordering::Release);
        h.wait_until(|s| !s.has_retry());
        assert!(!h.has_retry());
        h.app.shutting_down.store(false, Ordering::Release);

        h.fail_next_show("failure after quit cancelled");
        h.slots_at(Some(Rect::new(240.0, 45.0, 780.0, 620.0)), Vec::new());
        h.wait_until(|s| s.show_calls().len() >= shown_before_quit + 3);
        let shows = h.show_calls();
        assert_eq!(shows.len(), shown_before_quit + 3);
        assert_eq!(shows[shown_before_quit + 2]["width"], json!(780.0));
        assert!(!h.has_retry());

        let h = SlotApp::build(EngineBackend::Linux, true);
        h.slots(Vec::new());
        assert_eq!(h.transport.held_creates.lock().len(), 1);
        for _ in 0..(PAGE_SLOT_ATTEMPTS + 2) {
            h.app.reconcile();
        }
        assert!(h.show_calls().is_empty() && !h.has_retry());
        assert!(!h.app.bridge.lock().engine_active.contains_key(&h.window));
        let finish = h.transport.held_creates.lock().pop().unwrap();
        let id = h.transport.next_tab.fetch_add(1, Ordering::Relaxed) + 1;
        finish(Ok(json!({ "tab": id })));
        h.pump_all();
        let shows = h.show_calls();
        assert_eq!(shows.len(), 1);
        assert_eq!(
            (
                &shows[0]["visible"],
                &shows[0]["width"],
                &shows[0]["height"]
            ),
            (&json!(true), &json!(700.0), &json!(560.0))
        );
        let live_tab = h.app.engine_tab(&h.tab);
        assert!(live_tab.is_some());
        assert_eq!(
            h.app.bridge.lock().engine_active.get(&h.window).copied(),
            live_tab
        );
    }

    #[test]
    fn desktop_page_slots_send_the_window_corner_radius() {
        let h = SlotApp::build(EngineBackend::Windows, false);
        h.slots_with_radius_at(Some(h.frame), Vec::new(), 18.0, 0.0);
        let shows = h.show_calls();
        assert_eq!(shows.len(), 1);
        assert_eq!(shows[0]["radius"], json!(18.0));
        assert_eq!(shows[0]["topRadius"], json!(0.0));
        h.slots_with_radius_at(Some(h.frame), Vec::new(), 18.0, 0.0);
        assert_eq!(
            h.show_calls().len(),
            1,
            "the same frame and radii do not resend the page slot"
        );
        h.slots_with_radius_at(Some(h.frame), Vec::new(), 20.0, 0.0);
        let shows = h.show_calls();
        assert_eq!(shows.len(), 2, "a changed radius updates the page corners");
        assert_eq!(shows[1]["radius"], json!(20.0));
        h.slots_with_radius_at(Some(h.frame), Vec::new(), 20.0, 20.0);
        let shows = h.show_calls();
        assert_eq!(shows.len(), 3, "a changed top radius updates the page");
        assert!(shows[2].get("topRadius").is_none());
        h.slots_with_radius_at(Some(h.frame), Vec::new(), 0.0, 0.0);
        let shows = h.show_calls();
        assert_eq!(shows.len(), 4);
        assert!(shows[3].get("radius").is_none() && shows[3].get("topRadius").is_none());
    }

    fn create_profile(world: &World, name: &str) -> ProfileId {
        world
            .app
            .dispatch_action(Action::CreateProfile {
                name: name.into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap()
    }

    fn switch_profile(world: &World, window: &WindowId, profile: &ProfileId) {
        world
            .app
            .dispatch_action(Action::SwitchProfile {
                window: window.clone(),
                profile: profile.clone(),
            })
            .unwrap();
        world.pump();
    }

    fn open_tab(world: &World, window: &WindowId, tab: ardia_state::actions::NewTab) -> TabId {
        let id = world
            .app
            .dispatch_action(Action::NewTab {
                window: window.clone(),
                tab,
            })
            .unwrap()
            .tab
            .unwrap();
        world.pump();
        id
    }

    fn unbind_and_close(world: &World, tab: &TabId) {
        if let Some(et) = world.app.engine_tab(tab) {
            world.app.unbind_tab(tab);
            let _ = world.engine.close_now(et);
        }
    }

    fn close_matching_tabs(world: &World, pred: impl Fn(&ardia_state::tabs::Tab) -> bool) {
        let tabs: Vec<TabId> = world
            .app
            .store()
            .snapshot()
            .tabs
            .values()
            .filter(|t| pred(t))
            .map(|t| t.id.clone())
            .collect();
        for tab in &tabs {
            unbind_and_close(world, tab);
        }
    }

    fn open_private_window(world: &World, work: &ProfileId, url: &str) -> (ProfileId, TabId) {
        let private_window = world
            .app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: Some(work.clone()),
                url: Some(url.into()),
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        world.pump();
        let state = world.app.store().snapshot();
        let listed = state.window(private_window.as_str()).unwrap();
        (listed.profile_id.clone(), listed.tab_ids[0].clone())
    }

    fn hard_reload_count(world: &World, et: EngineTabId) -> usize {
        world
            .engine
            .calls()
            .into_iter()
            .filter(|c| *c == MockCall::Tab(et, TabCommand::ReloadIgnoringCache))
            .count()
    }

    #[test]
    fn restore_before_close_profile_probe_and_new_tab_mark_rules() {
        let world = World::new(1);
        let tab = &world.hidden[0];
        let old_url = "https://away.example/";
        world
            .app
            .dispatch_action(Action::SetPin {
                tab: tab.clone(),
                pin: Some(ardia_state::model::TabPin::Row),
            })
            .unwrap();
        let pinned = world.app.store().snapshot().tabs[tab].url.clone();
        world
            .app
            .dispatch_action(Action::Navigate {
                tab: tab.clone(),
                input: old_url.into(),
            })
            .unwrap();
        world.pump();
        let profile = world.app.store().snapshot().tabs[tab].profile_id.clone();
        assert_eq!(world.app.store().snapshot().tabs[tab].url, old_url);
        world.app.unbind_tab(tab);

        let consumed = Arc::new(AtomicBool::new(false));
        let c1 = consumed.clone();
        world
            .engine
            .set_service_handler("ac_tab_restore_take", move |_, args| {
                c1.store(!args["keep"].as_bool().unwrap_or(false), Ordering::Relaxed);
                Ok(json!({ "state": json!([old_url]).to_string(), "entry": 41 }))
            });
        let c2 = consumed.clone();
        world
            .engine
            .set_service_handler("ac_tab_restore_forget", move |_, _| {
                c2.store(true, Ordering::Relaxed);
                Ok(json!({}))
            });
        world.engine.gate().hold_services(&["ac_tab_restore_take"]);
        let engine: Arc<dyn BrowserEngine> = world.engine.clone();
        world
            .app
            .restore_through_engine(tab, "old-history", &profile, &engine);
        let held = world.engine.gate().held();
        assert_eq!(held.len(), 1);
        world
            .app
            .dispatch_action(Action::CloseTabs {
                tabs: vec![tab.clone()],
                last_closes_window: false,
            })
            .unwrap();
        assert!(world.app.store().snapshot().tabs[tab].page.is_asleep());
        world
            .app
            .dispatch_action(Action::ActivateTab { tab: tab.clone() })
            .unwrap();
        assert!(world.engine.gate().release(held[0].id));
        world.app.poll_parked();
        world.pump();
        assert_eq!(
            world.engine.tab_info(world.engine_tab(tab)).unwrap().url,
            pinned
        );
        assert!(!consumed.load(Ordering::Relaxed));

        let engine = ardia_engine::MockBrowserEngine::started();
        let work = futures::executor::block_on(engine.load_profile("Profile work")).unwrap();
        let live_info = engine.profile_info(work).unwrap();
        assert!(!engine_profile_gone(&engine, work));
        assert_eq!(
            profile_info_status(&Ok(live_info.clone())),
            ProfileStatus::Live
        );
        assert_eq!(
            profile_info_status(&Ok(ardia_engine::ProfileInfo {
                destroyed: true,
                ..live_info
            })),
            ProfileStatus::Gone
        );
        assert_eq!(
            profile_info_status(&Err(EngineError::UnknownProfile(work))),
            ProfileStatus::Gone
        );
        for err in [
            EngineError::NotStarted,
            EngineError::Cancelled,
            EngineError::Failed("transient".into()),
        ] {
            assert_eq!(profile_info_status(&Err(err)), ProfileStatus::Indeterminate);
        }
        assert_eq!(engine.unload_idle_profile(work), Ok("released".into()));
        assert!(engine_profile_gone(&engine, work));

        let world = World::new(1);
        let tab = world.hidden[0].clone();
        let et = world.engine_tab(&tab);
        let window = world.app.store().snapshot().tabs[&tab].window_id.clone();
        world.app.bridge.lock().runtime_mut(&tab).engine.new_tab = true;
        world.app.unbind_tab(&tab);
        assert!(!world.app.shows_engine_new_tab(&tab));
        world.app.bridge.lock().runtime_mut(&tab).engine.new_tab = true;
        world.app.bind_tab(&tab, et, &window);
        assert!(!world.app.shows_engine_new_tab(&tab));
        world.app.bridge.lock().runtime_mut(&tab).engine.new_tab = true;
        world.app.bind_tab(&tab, et, &window);
        assert!(world.app.shows_engine_new_tab(&tab));

        let world = World::new(1);
        let tab = world.hidden[0].clone();
        let profile = world.app.store().snapshot().tabs[&tab].profile_id.clone();
        let ep = world.app.engine_profile(&profile).unwrap();
        let et = world.app.engine_tab(&tab).unwrap();
        world
            .engine
            .fail_profile_info(ep, Some(EngineError::BadReply("transient".into())));
        world.engine.close_now(et).unwrap();
        world.pump();
        assert!(world.app.store().snapshot().tab(tab.as_str()).is_some());
        assert_eq!(world.app.engine_profile(&profile), Some(ep));
        world.engine.fail_profile_info(ep, None);
    }

    #[test]
    fn profile_failure_recovery_generations_and_private_profile_reloads() {
        let world = World::new(1);
        let work = create_profile(&world, "Work");
        let default_engine = world.engine.default_profile().unwrap();
        world
            .app
            .bridge
            .lock()
            .profile_waits
            .insert(work.clone(), 77);
        world.app.profile_ready(
            &work,
            77,
            ExpectedProfile::Regular(work.as_str().to_owned()),
            Ok(default_engine),
        );
        assert_eq!(
            world.app.bridge.lock().profile_failures.get(&work).copied(),
            Some(1)
        );
        assert_eq!(world.app.engine_profile(&work), None);

        let started = crate::telemetry::test_client::start_isolated(true);
        let consent = ardia_telemetry::consent_now();
        let world = World::new(1);
        let window = world.app.store().snapshot().window_order[0].clone();
        let work = create_profile(&world, "Profile 2");
        switch_profile(&world, &window, &work);
        let tab = open_tab(
            &world,
            &window,
            ardia_state::actions::NewTab {
                url: Some("https://x.com/?lang=en".into()),
                profile: Some(work.clone()),
                ..Default::default()
            },
        );
        world
            .app
            .dispatch_action(Action::PinTabs {
                tabs: vec![tab.clone()],
                pin: Some(ardia_state::model::TabPin::Tile { folder: None }),
            })
            .unwrap();
        world.pump();
        let old_ep = world.app.engine_profile(&work).unwrap();
        close_matching_tabs(&world, |t| t.profile_id == work);
        assert_eq!(
            world.engine.unload_idle_profile(old_ep),
            Ok("released".into())
        );
        assert!(engine_profile_gone(world.engine.as_ref(), old_ep));
        {
            let mut bridge = world.app.bridge.lock();
            bridge
                .profile_failures
                .insert(work.clone(), PROFILE_ATTEMPTS);
            bridge
                .stale_profile_recoveries
                .insert(work.clone(), PROFILE_ATTEMPTS);
        }
        assert_eq!(world.app.engine_tab(&tab), None);
        let _ = ardia_telemetry::counts::take(consent.as_ref());
        world.app.send(HostCommand::Reload(tab.clone(), false));
        world.pump();
        let recovered = world.app.engine_tab(&tab).expect("recovered");
        assert_eq!(
            world.engine.tab_info(recovered).unwrap().url,
            "https://x.com/?lang=en"
        );
        assert!(!world.app.bridge.lock().profile_failures.contains_key(&work));
        assert!(
            !world
                .app
                .bridge
                .lock()
                .stale_profile_recoveries
                .contains_key(&work)
        );
        assert_eq!(
            ardia_telemetry::counts::take(consent.as_ref())
                .get("stale_engine_profiles_recovered")
                .and_then(Value::as_u64),
            Some(1)
        );
        drop(started);

        let world = World::new(1);
        let work = create_profile(&world, "Profile 2");
        let _ = world.app.resolve_profile(&work);
        world.pump();
        let gen_b = world.app.engine_profile(&work).unwrap();
        let old_gen_a = world.engine.default_profile().unwrap();
        assert_ne!(old_gen_a, gen_b);
        world.app.recover_stale_engine_profile(old_gen_a, &work);
        assert_eq!(world.app.engine_profile(&work), Some(gen_b));
        assert!(
            !world
                .app
                .bridge
                .lock()
                .stale_profile_recoveries
                .contains_key(&work)
        );

        let world = World::new(1);
        let window = world.app.store().snapshot().window_order[0].clone();
        let bg = world.hidden[0].clone();
        let profile = world.app.store().snapshot().tabs[&bg].profile_id.clone();
        let ep = world.app.engine_profile(&profile).unwrap();
        let ew = world.app.engine_window(&window).unwrap();
        world
            .app
            .bridge
            .lock()
            .stale_profile_recoveries
            .insert(profile.clone(), 2);
        let extra = world
            .engine
            .open_tab(
                ew,
                OpenTab {
                    url: "https://example.com/bg-bind".into(),
                    profile: ep,
                    foreground: false,
                    container: None,
                },
            )
            .unwrap();
        world.app.bind_tab_in(&bg, extra, &window, Some(ep));
        assert_eq!(
            world
                .app
                .bridge
                .lock()
                .stale_profile_recoveries
                .get(&profile)
                .copied(),
            Some(2)
        );

        let world = World::new(0);
        let window = world.app.store().snapshot().window_order[0].clone();
        let work = create_profile(&world, "Work");
        switch_profile(&world, &window, &work);
        let bg = open_tab(
            &world,
            &window,
            ardia_state::actions::NewTab {
                url: Some("https://example.com/saved-bg".into()),
                background: true,
                ..Default::default()
            },
        );
        switch_profile(&world, &window, &ProfileId::default_profile());
        let dead_profile = world.app.engine_profile(&work).unwrap();
        close_matching_tabs(&world, |t| t.profile_id == work);
        assert_eq!(
            world.engine.unload_idle_profile(dead_profile),
            Ok("released".into())
        );
        world
            .app
            .bridge
            .lock()
            .stale_profile_recoveries
            .insert(work.clone(), PROFILE_ATTEMPTS - 1);
        world.app.reconcile();
        assert_eq!(
            world
                .app
                .bridge
                .lock()
                .stale_profile_recoveries
                .get(&work)
                .copied(),
            Some(PROFILE_ATTEMPTS)
        );
        assert!(!world.app.bridge.lock().profile_failures.contains_key(&work));
        world.pump();
        assert!(world.app.engine_tab(&bg).is_some());
        let second_dead = world.app.engine_profile(&work).unwrap();
        world
            .app
            .bridge
            .lock()
            .stale_profile_recoveries
            .insert(work.clone(), PROFILE_ATTEMPTS - 1);
        world.app.recover_stale_engine_profile(second_dead, &work);
        world.app.recover_stale_engine_profile(second_dead, &work);
        assert_eq!(
            world
                .app
                .bridge
                .lock()
                .stale_profile_recoveries
                .get(&work)
                .copied(),
            Some(PROFILE_ATTEMPTS)
        );
        assert!(!world.app.bridge.lock().profile_failures.contains_key(&work));

        let world = World::new(0);
        let window = world.app.store().snapshot().window_order[0].clone();
        let work = create_profile(&world, "Work");
        switch_profile(&world, &window, &work);
        let (private_profile, private_tab) =
            open_private_window(&world, &work, "https://private.example/stale");
        assert!(private_profile.is_incognito() && world.app.engine_tab(&private_tab).is_some());
        let stale_both = || {
            let old_work = world.app.engine_profile(&work).unwrap();
            let old_private = world.app.engine_profile(&private_profile).unwrap();
            close_matching_tabs(&world, |t| {
                t.profile_id == work || t.profile_id == private_profile
            });
            world.app.forget_engine_profile(old_private);
            let _ = world.engine.release_profile(old_private);
            assert_eq!(
                world.engine.unload_idle_profile(old_work),
                Ok("released".into())
            );
            assert_eq!(world.app.engine_profile(&private_profile), None);
            assert_eq!(world.app.engine_profile(&work), Some(old_work));
        };
        for via_reload in [false, true] {
            let before_gen = world.app.bridge.lock().profile_generation(&work);
            stale_both();
            if via_reload {
                world
                    .app
                    .bridge
                    .lock()
                    .profile_failures
                    .insert(private_profile.clone(), PROFILE_ATTEMPTS);
                world
                    .app
                    .send(HostCommand::Reload(private_tab.clone(), false));
            } else {
                let _ = world.app.resolve_profile(&private_profile);
            }
            world.pump();
            let recovered_work = world.app.engine_profile(&work).unwrap();
            assert!(!engine_profile_gone(world.engine.as_ref(), recovered_work));
            assert!(world.app.bridge.lock().profile_generation(&work) > before_gen);
            let recovered = world
                .app
                .engine_tab(&private_tab)
                .expect("private recovered");
            assert_eq!(
                world.engine.tab_info(recovered).unwrap().url,
                "https://private.example/stale"
            );
        }

        let world = World::new(0);
        let window = world.app.store().snapshot().window_order[0].clone();
        let work = create_profile(&world, "Work");
        switch_profile(&world, &window, &work);
        let (private_profile, private_tab) =
            open_private_window(&world, &work, "https://private.example/late");
        let expected_folder = world.app.store().snapshot().engine_profile(&work);
        let old_private = world.app.engine_profile(&private_profile).unwrap();
        unbind_and_close(&world, &private_tab);
        world.app.forget_engine_profile(old_private);
        let _ = world.engine.release_profile(old_private);
        let stale_gen_a = world.engine.default_profile().unwrap();
        let live_gen_b = world.app.engine_profile(&work).unwrap();
        assert_ne!(stale_gen_a, live_gen_b);
        let wait_id = {
            let mut bridge = world.app.bridge.lock();
            bridge.next_profile_wait = bridge.next_profile_wait.wrapping_add(1).max(1);
            let id = bridge.next_profile_wait;
            bridge.profile_waits.insert(private_profile.clone(), id);
            id
        };
        world.pump();
        assert_eq!(world.app.engine_tab(&private_tab), None);
        world.app.profile_ready(
            &private_profile,
            wait_id,
            ExpectedProfile::Private {
                original: work.clone(),
                original_engine: stale_gen_a,
                expected_folder,
            },
            Err(EngineError::UnknownProfile(stale_gen_a)),
        );
        world.pump();
        assert_eq!(world.app.engine_profile(&work), Some(live_gen_b));
        let recovered = world.app.engine_tab(&private_tab).expect("recovered");
        assert_eq!(
            world.engine.tab_info(recovered).unwrap().url,
            "https://private.example/late"
        );
    }

    #[test]
    fn deferred_home_reloads_only_count_when_the_engine_accepts_them() {
        use ardia_state::new_tab_home::NewTabHome;

        let _scope = crate::control_scope::ControlScope::isolated();
        for hard in [false, true] {
            for cancel in [false, true] {
                let world = World::new(1);
                let tab = world.front.clone();
                unbind_and_close(&world, &tab);
                world.engine.defer_tab_opens(true);
                world.app.dispatch_quietly(NewTabHome::opening(tab.clone()));
                world.app.send(HostCommand::Reload(tab.clone(), hard));
                world.pump();
                let opening = world.app.engine_tab(&tab).unwrap();
                let untouched = || {
                    world.app.store().snapshot().tabs[&tab]
                        .live
                        .new_tab_home
                        .is_some()
                };
                assert!(untouched());
                if cancel {
                    world.app.send(HostCommand::StopLoading(tab.clone()));
                }
                world.engine.finish_tab_open(opening);
                world.pump();
                assert_eq!(untouched(), cancel);
                assert_eq!(
                    hard_reload_count(&world, opening),
                    usize::from(hard && !cancel)
                );
            }
        }
    }

    #[test]
    fn reload_and_hard_reload_edge_cases_across_sleep_closing_deferred_and_stale_profiles() {
        let world = World::new(1);
        let tab = world.hidden[0].clone();
        world.app.dispatch_quietly(Action::SleepTabs {
            tabs: vec![tab.clone()],
        });
        unbind_and_close(&world, &tab);
        world.pump();
        assert!(world.app.store().snapshot().tabs[&tab].page.is_asleep());
        world.app.send(HostCommand::Reload(tab.clone(), false));
        world.pump();
        assert!(world.app.store().snapshot().tabs[&tab].page.is_asleep());
        assert_eq!(world.app.engine_tab(&tab), None);

        let world = World::new(1);
        let window = world.app.store().snapshot().window_order[0].clone();
        let tab = open_tab(
            &world,
            &window,
            ardia_state::actions::NewTab {
                url: Some("ardia://history".into()),
                ..Default::default()
            },
        );
        assert!(ardia_ui::InternalPage::of(&world.app.store().snapshot().tabs[&tab].url).is_some());
        unbind_and_close(&world, &tab);
        world
            .app
            .bridge
            .lock()
            .profile_failures
            .insert(ProfileId::default_profile(), PROFILE_ATTEMPTS);
        world.app.dispatch_quietly(Action::Navigate {
            tab: tab.clone(),
            input: "https://example.com/after-internal".into(),
        });
        assert_eq!(world.app.engine_tab(&tab), None);
        assert_eq!(
            world.app.store().snapshot().tabs[&tab]
                .live
                .navigation
                .as_deref(),
            Some("https://example.com/after-internal")
        );
        world.app.send(HostCommand::Reload(tab.clone(), false));
        world.pump();
        let recovered = world.app.engine_tab(&tab).expect("materialized");
        assert_eq!(
            world.engine.tab_info(recovered).unwrap().url,
            "https://example.com/after-internal"
        );

        let world = World::new(1);
        let window = world.app.store().snapshot().window_order[0].clone();
        let tab = open_tab(
            &world,
            &window,
            ardia_state::actions::NewTab {
                url: Some("https://example.com/hard".into()),
                ..Default::default()
            },
        );
        unbind_and_close(&world, &tab);
        world.app.send(HostCommand::Reload(tab.clone(), true));
        world.pump();
        let recovered = world.app.engine_tab(&tab).unwrap();
        assert_eq!(hard_reload_count(&world, recovered), 1);

        let world = World::new(1);
        let window = world.app.store().snapshot().window_order[0].clone();
        let tab = world.front.clone();
        let profile = world.app.store().snapshot().tabs[&tab].profile_id.clone();
        let ew = world.app.engine_window(&window).unwrap();
        let ep = world.app.engine_profile(&profile).unwrap();
        world.app.forget_engine_profile(ep);
        world
            .app
            .bridge
            .lock()
            .profile_failures
            .insert(profile.clone(), PROFILE_ATTEMPTS);
        unbind_and_close(&world, &tab);
        world.pump();
        world
            .app
            .bridge
            .lock()
            .closing_windows
            .insert(ew, crate::counted::token());
        world
            .app
            .dispatch_quietly(ardia_state::new_tab_home::NewTabHome::opening(tab.clone()));
        world.app.send(HostCommand::Reload(tab.clone(), true));
        world.pump();
        assert_eq!(world.app.engine_tab(&tab), None);
        assert_eq!(
            world.app.store().snapshot().tabs[&tab].live.new_tab_home,
            Some(ardia_state::new_tab_home::NewTabHome::Opening)
        );
        assert_eq!(
            world
                .app
                .bridge
                .lock()
                .profile_failures
                .get(&profile)
                .copied(),
            Some(PROFILE_ATTEMPTS)
        );
        assert!(!world.app.bridge.lock().hard_reload_on_bind(&tab));

        let world = World::new(1);
        let window = world.app.store().snapshot().window_order[0].clone();
        let bg = open_tab(
            &world,
            &window,
            ardia_state::actions::NewTab {
                url: Some("https://example.com/bg-idle".into()),
                background: true,
                ..Default::default()
            },
        );
        unbind_and_close(&world, &bg);
        world.app.dispatch_quietly(Action::ForgetPages {
            tabs: vec![bg.clone()],
        });
        world.pump();
        assert_eq!(
            world.app.store().snapshot().tabs[&bg].page.kind,
            PageKind::Idle
        );
        world.app.send(HostCommand::Reload(bg.clone(), true));
        world.pump();
        let opened = world.app.engine_tab(&bg).unwrap();
        assert_eq!(
            world.engine.tab_info(opened).unwrap().url,
            "https://example.com/bg-idle"
        );
        assert_eq!(hard_reload_count(&world, opened), 1);

        for regular_first in [false, true] {
            let world = World::new(1);
            let tab = world.front.clone();
            unbind_and_close(&world, &tab);
            world.engine.defer_tab_opens(true);
            world
                .app
                .send(HostCommand::Reload(tab.clone(), !regular_first));
            world.pump();
            let opening = world.app.engine_tab(&tab).unwrap();
            if regular_first {
                assert!(!world.app.bridge.lock().hard_reload_on_bind(&tab));
                world.app.send(HostCommand::Reload(tab.clone(), true));
            }
            assert!(world.app.bridge.lock().hard_reload_on_bind(&tab));
            assert_eq!(hard_reload_count(&world, opening), 0);
            world.engine.finish_tab_open(opening);
            world.pump();
            assert!(!world.app.bridge.lock().hard_reload_on_bind(&tab));
            assert_eq!(hard_reload_count(&world, opening), 1);
        }

        let world = World::new(1);
        let tab = world.hidden[0].clone();
        unbind_and_close(&world, &tab);
        world.engine.defer_tab_opens(true);
        world.app.send(HostCommand::Reload(tab.clone(), true));
        world.pump();
        assert!(world.app.bridge.lock().hard_reload_on_bind(&tab));
        world
            .app
            .dispatch_action(Action::SleepTabs {
                tabs: vec![tab.clone()],
            })
            .unwrap();
        assert!(!world.app.bridge.lock().hard_reload_on_bind(&tab));
        world.engine.defer_tab_opens(false);
        world
            .app
            .dispatch_action(Action::ActivateTab { tab: tab.clone() })
            .unwrap();
        world.pump();
        let woke = world.app.engine_tab(&tab).unwrap();
        assert_eq!(hard_reload_count(&world, woke), 0);

        let world = World::new(1);
        let tab = world.front.clone();
        let profile = world.app.store().snapshot().tabs[&tab].profile_id.clone();
        unbind_and_close(&world, &tab);
        world
            .app
            .bridge
            .lock()
            .stale_profile_recoveries
            .insert(profile.clone(), 2);
        world.engine.defer_tab_opens(true);
        world.app.reconcile();
        let opening = world.app.engine_tab(&tab).unwrap();
        assert_eq!(world.engine.tab_info(opening).unwrap().tab_id, 0);
        assert_eq!(
            world
                .app
                .bridge
                .lock()
                .stale_profile_recoveries
                .get(&profile)
                .copied(),
            Some(2)
        );
        world.engine.finish_tab_open(opening);
        world.pump();
        assert!(
            !world
                .app
                .bridge
                .lock()
                .stale_profile_recoveries
                .contains_key(&profile)
        );

        let world = World::new(0);
        let window = world.app.store().snapshot().window_order[0].clone();
        let work = create_profile(&world, "Work");
        switch_profile(&world, &window, &work);
        let tab = open_tab(
            &world,
            &window,
            ardia_state::actions::NewTab {
                url: Some("https://example.com/stale-hard".into()),
                ..Default::default()
            },
        );
        let old_profile = world.app.engine_profile(&work).unwrap();
        let old_tab = world.app.engine_tab(&tab).unwrap();
        close_matching_tabs(&world, |t| t.profile_id == work && t.id != tab);
        world.engine.close_now(old_tab).unwrap();
        assert_eq!(
            world.engine.unload_idle_profile(old_profile),
            Ok("released".into())
        );
        assert_eq!(world.app.engine_tab(&tab), Some(old_tab));
        world.app.send(HostCommand::Reload(tab.clone(), true));
        world.pump();
        let replacement = world.app.engine_tab(&tab).unwrap();
        assert_ne!(replacement, old_tab);
        assert_eq!(hard_reload_count(&world, replacement), 1);

        let world = World::new(1);
        let tab = world.front.clone();
        unbind_and_close(&world, &tab);
        world.engine.defer_tab_opens(true);
        world.app.send(HostCommand::Reload(tab.clone(), true));
        world.pump();
        let opening = world.app.engine_tab(&tab).unwrap();
        assert!(world.app.bridge.lock().hard_reload_on_bind(&tab));
        world.engine.finish_tab_open(opening);
        world.app.send(HostCommand::Reload(tab.clone(), true));
        assert!(!world.app.bridge.lock().hard_reload_on_bind(&tab));
        world.pump();
        assert_eq!(hard_reload_count(&world, opening), 1);
    }

    #[test]
    fn a_pinned_tab_moved_onto_a_new_engine_page_places_that_page_pinned() {
        let world = World::new(1);
        let window = world.app.store().snapshot().window_order[0].clone();
        let tab = world.hidden[0].clone();
        world
            .app
            .dispatch_action(Action::SetPin {
                tab: tab.clone(),
                pin: Some(ardia_state::model::TabPin::Row),
            })
            .unwrap();
        world.pump();
        let pinned_places = |page: EngineTabId| {
            world
                .engine
                .calls()
                .into_iter()
                .filter(|call| {
                    matches!(
                        call,
                        MockCall::Window(_, ardia_engine::WindowCommand::PlaceTab { tab, pinned: true, .. })
                            if *tab == page
                    )
                })
                .count()
        };
        assert_eq!(pinned_places(world.engine_tab(&tab)), 1);
        let profile = world.app.store().snapshot().tabs[&tab].profile_id.clone();
        let ep = world.app.engine_profile(&profile).unwrap();
        let ew = world.app.engine_window(&window).unwrap();
        let fresh = world
            .engine
            .open_tab(
                ew,
                OpenTab {
                    url: "https://hidden-0.example/".into(),
                    profile: ep,
                    foreground: false,
                    container: None,
                },
            )
            .unwrap();
        world.app.bind_tab_in(&tab, fresh, &window, Some(ep));
        world.pump();
        assert_eq!(pinned_places(fresh), 1);
    }

    #[test]
    fn engine_restore_url_blocks_destructive_chrome_commands_but_keeps_pages() {
        for blocked in [
            "ardia://restart",
            "ARDIA://Restart/now",
            "chrome://restart",
            "about:restart",
            "ardia://quit",
            "ardia://crash",
            "chrome://kill",
            "chrome://inducebrowsercrashforrealz",
        ] {
            assert_eq!(engine_restore_url(blocked), "", "{blocked}");
        }
        assert_eq!(engine_restore_url("ardia://flags"), "chrome://flags");
        assert_eq!(
            engine_restore_url("chrome://extensions"),
            "chrome://extensions"
        );
        assert_eq!(
            engine_restore_url("https://example.com"),
            "https://example.com"
        );
    }

    #[test]
    fn bridge_tab_binding_and_icon_stay_single_source_of_truth() {
        let mut bridge = crate::coordinator::Bridge::default();
        let tab = TabId::new("tab-a");
        let win1 = WindowId::new("win-1");
        let win2 = WindowId::new("win-2");
        let profile = EngineProfileId::from_raw(7).expect("non-zero");
        let container = ardia_state::ContainerId::new("work");
        bridge.tab_bindings.insert(
            tab.clone(),
            crate::coordinator::TabBinding {
                window: win1.clone(),
                profile: Some((profile, Some(3))),
                container: Some(container.clone()),
            },
        );
        assert_eq!(bridge.tab_home(&tab), Some(&win1));
        assert_eq!(bridge.tab_profile(&tab), Some(profile));
        assert_eq!(bridge.tab_engine_profile(&tab), Some((profile, Some(3))));
        assert_eq!(bridge.tabs_in_window(&win1), vec![tab.clone()]);

        bridge.set_tab_home(tab.clone(), win2.clone());
        assert_eq!(bridge.tab_home(&tab), Some(&win2));
        assert_eq!(bridge.tab_profile(&tab), Some(profile));
        assert_eq!(
            bridge
                .tab_bindings
                .get(&tab)
                .and_then(|binding| binding.container.as_ref()),
            Some(&container)
        );
        assert!(bridge.tabs_in_window(&win1).is_empty());
        assert_eq!(bridge.tabs_in_window(&win2), vec![tab.clone()]);

        let themed = ardia_theme::IconTheme::Template {
            mean: ardia_theme::RgbaColor::rgb8(20, 20, 20),
            spread: 0.1,
        };
        bridge.tab_icons.insert(
            tab.clone(),
            crate::coordinator::TabIcon {
                url: Some("https://example.com/favicon.ico".to_owned()),
                page: Some("https://example.com/".to_owned()),
                theme: Some(themed),
            },
        );
        assert_eq!(bridge.tab_icon_theme(&tab), Some(themed));
        bridge.set_tab_icon_theme(&tab, None);
        assert_eq!(bridge.tab_icon_theme(&tab), None);
        assert!(bridge.tab_icons.contains_key(&tab));
        bridge.clear_tab_icon(&tab);
        assert!(!bridge.tab_icons.contains_key(&tab));
    }

    #[test]
    fn unbind_resets_engine_state_but_keeps_the_open_tabs_runtime() {
        let world = World::new(1);
        let tab = &world.hidden[0];
        assert!(world.app.engine_tab(tab).is_some());
        {
            let mut bridge = world.app.bridge.lock();
            bridge.defer_reload(tab, true);
            bridge.set_link_peek(tab, Instant::now());
            bridge
                .focused_link_frames
                .insert(tab.clone(), "main".into());
            let runtime = bridge.runtime_mut(tab);
            runtime.engine = crate::coordinator::EngineTabState {
                applied: Some(Default::default()),
                devtools_open: true,
                devtools_tool: Some(ardia_ui::DevToolsTool::Network),
                pending_restore: Some(1),
                pending_extension: Some(Box::new(crate::extensions::PendingExtension::Action(
                    "a".into(),
                    None,
                ))),
                new_tab: true,
                theme_stale: true,
                home: crate::coordinator::TabHomeState {
                    pending_auto_home: true,
                    document: Some(crate::coordinator::HomeDocument {
                        count: 1,
                        history_index: Some(0),
                    }),
                    over_new_tab: Some(crate::coordinator::HomeOverNewTab::Committed(1)),
                },
                first_page: crate::coordinator::FirstPage::Committed,
            };
            runtime.media_access = Some(ardia_engine::MediaAccess {
                camera: true,
                ..Default::default()
            });
            runtime.scrolled_down = true;
            runtime.back_to_new_tab = true;
            runtime.new_tab_shown = Some(Default::default());
            runtime.action_states = Some(Default::default());
            runtime.launch_card = true;
            runtime.closing = true;
            runtime.replace_note = Some(ardia_ui::host::ReplaceNote {
                text: String::new(),
                error: false,
                at_ms: 0,
            });
        }
        world
            .app
            .dispatch_quietly(ardia_state::new_tab_home::NewTabHome::opening(tab.clone()));
        world.app.unbind_tab(tab);
        assert_eq!(
            world.app.store().snapshot().tabs[tab].live.new_tab_home,
            Some(ardia_state::new_tab_home::NewTabHome::Opening)
        );
        let bridge = world.app.bridge.lock();
        let runtime = &bridge.tab_runtime[tab];
        assert_eq!(runtime.engine, Default::default());
        assert!(!bridge.focused_link_frames.contains_key(tab));
        assert!(runtime.media_access.is_none());
        assert!(bridge.hard_reload_on_bind(tab));
        assert!(runtime.scrolled_down);
        assert!(runtime.back_to_new_tab);
        assert!(runtime.new_tab_shown.is_some());
        assert!(runtime.action_states.is_some());
        assert!(runtime.launch_card);
        assert!(runtime.has_link_peek());
        assert!(runtime.closing);
        assert!(runtime.replace_note.is_some());
    }

    #[test]
    fn link_peek_count_tracks_replacement_expiry_consumption_and_close() {
        let world = World::new(0);
        let mut bridge = crate::coordinator::Bridge::default();
        let open = &world.front;
        let closed = TabId::new("tab-closed");
        let start = Instant::now();
        let now = start + crate::link_clicks::BLOCKED_REDIRECT_WINDOW + Duration::from_secs(1);
        bridge.set_link_peek(open, start);
        bridge.set_link_peek(open, now);
        bridge.set_link_peek(&closed, start);
        assert_eq!(bridge.link_peek_count, 2);
        bridge.retain_link_peeks(now, |_| true);
        assert_eq!(bridge.link_peek_count, 1);
        assert_eq!(bridge.take_link_peek(open), Some(now));
        assert_eq!(bridge.take_link_peek(open), None);
        assert_eq!(bridge.link_peek_count, 0);
        bridge.set_link_peek(&closed, now);
        bridge.forget_closed_tabs(&world.app.store().snapshot());
        assert_eq!(bridge.link_peek_count, 0);
    }

    #[test]
    fn retained_popup_only_tabs_are_pruned() {
        let mut bridge = crate::coordinator::Bridge::default();
        let world = World::new(0);
        let closed = TabId::new("tab-closed");
        for tab in [&world.front, &closed] {
            bridge.prompts.block_popup(
                tab,
                ardia_engine::BlockedPopup {
                    id: "1".into(),
                    url: "https://example.com/".into(),
                    origin: "https://example.com".into(),
                },
            );
        }
        bridge.forget_closed_tabs(&world.app.store().snapshot());
        assert_eq!(bridge.prompts.blocked_popups(&world.front).len(), 1);
        assert!(bridge.prompts.blocked_popups(&closed).is_empty());
    }

    #[test]
    fn forget_closed_tabs_purges_icons_and_runtime_even_for_unbound_tabs() {
        let mut bridge = crate::coordinator::Bridge::default();
        let world = World::new(0);
        let open_tab = world.front.clone();
        let closed_tab = TabId::new("tab-closed");
        for tab in [&open_tab, &closed_tab] {
            bridge.tab_icons.insert(
                tab.clone(),
                crate::coordinator::TabIcon {
                    url: Some("https://example.com/icon.png".to_owned()),
                    page: Some("https://example.com/".to_owned()),
                    theme: Some(ardia_theme::IconTheme::Default),
                },
            );
            let runtime = bridge.runtime_mut(tab);
            runtime.engine.theme_stale = true;
            runtime.launch_card = true;
            runtime.closing = true;
            bridge.set_link_peek(tab, Instant::now());
        }
        bridge.forget_closed_tabs(&world.app.store().snapshot());
        assert!(bridge.tab_icons.contains_key(&open_tab));
        assert!(!bridge.tab_icons.contains_key(&closed_tab));
        let kept = &bridge.tab_runtime[&open_tab];
        assert!(kept.engine.theme_stale);
        assert!(kept.launch_card);
        assert!(kept.has_link_peek());
        assert_eq!(bridge.link_peek_count, 1);
        assert!(kept.closing);
        assert!(!bridge.tab_runtime.contains_key(&closed_tab));
    }
}

#[cfg(test)]
#[path = "reconcile_mute_tests.rs"]
mod mute_tests;

#[cfg(test)]
#[path = "reconcile_zoom_tests.rs"]
mod zoom_tests;
