use std::collections::HashMap;
use std::sync::Arc;

use ardia_engine::commands::ExtensionWindowState;
use ardia_engine::{BrowserEngine, EngineTabId, EngineWindowId, WindowCommand};
use ardia_state::windows::BrowserWindow;
use ardia_state::{BrowserState, TabId, WindowId};

use crate::coordinator::AppCoordinator;
use crate::maps::MirroredBiMap;

#[derive(Clone, Debug, PartialEq, Eq)]
struct ExtensionWindow {
    engine_window: EngineWindowId,
    tabs: Vec<EngineTabId>,
    focused: bool,
    state: ExtensionWindowState,
    active: Option<EngineTabId>,
    pinned: usize,
}

const PENDING_LIFETIME: std::time::Duration = std::time::Duration::from_secs(5);

struct PendingDone {
    request: String,
    awaits: Option<ExtensionWindowState>,
    from: Option<ExtensionWindowState>,
    awaits_focus: bool,
    noted: std::time::Instant,
}

impl PendingDone {
    fn expired(&self, now: std::time::Instant) -> bool {
        now.saturating_duration_since(self.noted) >= PENDING_LIFETIME
    }

    fn settled_by(&self, look: ExtensionWindowState, focused: bool) -> bool {
        (focused || !self.awaits_focus)
            && self
                .awaits
                .is_none_or(|wanted| wanted == look || self.from.is_some_and(|from| from != look))
    }
}

#[derive(Default)]
pub struct ExtensionWindows {
    sent: HashMap<WindowId, ExtensionWindow>,
    looks: HashMap<WindowId, ExtensionWindowState>,
    wanted_looks: HashMap<WindowId, ExtensionWindowState>,
    done: HashMap<WindowId, Vec<PendingDone>>,
    pub(crate) applying: bool,
    pub(crate) placements: HashMap<EngineTabId, Option<EngineTabId>>,
}

fn engine_tab_order(
    state: &BrowserState,
    window: &BrowserWindow,
    engine_tabs: &MirroredBiMap<TabId, EngineTabId>,
) -> (Vec<EngineTabId>, usize) {
    let (pinned, rest): (Vec<_>, Vec<_>) = window
        .tab_ids
        .iter()
        .filter_map(|id| state.tab(id.as_str()))
        .filter(|tab| tab.window_id == window.id)
        .partition(|tab| state.in_pinned_container(tab.id.as_str()));
    let pinned: Vec<EngineTabId> = pinned
        .iter()
        .filter_map(|tab| engine_tabs.by_left(&tab.id).copied())
        .collect();
    let pinned_count = pinned.len();
    let order = pinned
        .into_iter()
        .chain(
            rest.iter()
                .filter_map(|tab| engine_tabs.by_left(&tab.id).copied()),
        )
        .collect();
    (order, pinned_count)
}

fn saved_look(window: &BrowserWindow) -> ExtensionWindowState {
    if window.is_full_screen() {
        ExtensionWindowState::Fullscreen
    } else if window.maximized {
        ExtensionWindowState::Maximized
    } else {
        ExtensionWindowState::Normal
    }
}

impl AppCoordinator {
    pub(crate) fn presents_extension_windows(&self) -> bool {
        self.engine()
            .is_some_and(|engine| engine.is_started() && engine.presents_extension_windows())
    }

    pub fn follow_key_utility(&self, kind: Option<ardia_ui::UtilityWindowKind>) {
        let is_key = kind.is_some();
        let was_key = std::mem::replace(&mut *self.key_utility.lock(), kind).is_some();
        if was_key != is_key {
            self.sync_extension_windows_now();
        }
    }

    pub(crate) fn has_key_utility(&self) -> bool {
        self.key_utility.lock().is_some()
    }

    pub(crate) fn follow_window_looks(&self, looks: HashMap<WindowId, ExtensionWindowState>) {
        let changed = {
            let mut bridge = self.bridge.lock();
            let mut next = bridge.extension_windows.looks.clone();
            next.retain(|window, _| bridge.gpui.contains_key(window));
            next.extend(looks);
            let changed = bridge.extension_windows.looks != next;
            bridge.extension_windows.looks = next;
            changed
        };
        if changed {
            self.sync_extension_windows_now();
        }
    }

    pub(crate) fn note_extension_request_done(
        &self,
        window: &WindowId,
        request: &str,
        awaits: Option<ExtensionWindowState>,
        awaits_focus: bool,
    ) {
        let mut bridge = self.bridge.lock();
        let from = bridge.extension_windows.looks.get(window).copied();
        bridge
            .extension_windows
            .done
            .entry(window.clone())
            .or_default()
            .push(PendingDone {
                request: request.to_owned(),
                awaits,
                from,
                awaits_focus,
                noted: std::time::Instant::now(),
            });
    }

    pub(crate) fn want_window_look(&self, window: &WindowId, look: ExtensionWindowState) {
        let mut bridge = self.bridge.lock();
        let windows = &mut bridge.extension_windows;
        if windows
            .wanted_looks
            .insert(window.clone(), look)
            .is_some_and(|replaced| replaced != look)
        {
            for pending in windows.done.get_mut(window).into_iter().flatten() {
                pending.awaits = None;
            }
        }
    }

    pub(crate) fn take_wanted_looks<'a>(
        &self,
        shown: impl Iterator<Item = &'a WindowId>,
    ) -> Vec<(WindowId, ExtensionWindowState)> {
        let mut bridge = self.bridge.lock();
        let wanted = &mut bridge.extension_windows.wanted_looks;
        shown
            .filter_map(|window| wanted.remove(window).map(|look| (window.clone(), look)))
            .collect()
    }

    pub(crate) fn fail_extension_request(
        &self,
        engine: &dyn BrowserEngine,
        request: &str,
        error: &str,
    ) {
        ardia_telemetry::counts::count("extension_window_requests_failed");
        let messenger = {
            let bridge = self.bridge.lock();
            let live = bridge
                .windows
                .iter()
                .map(|(_, engine_window)| *engine_window)
                .filter(|engine_window| !bridge.closing_windows.contains_key(engine_window))
                .min();
            live.or_else(|| bridge.windows.iter().map(|(_, window)| *window).min())
        };
        let Some(messenger) = messenger else {
            log::debug!("extension request {request} failed with no window to say so: {error}");
            return;
        };
        log::info!("an extension's window request failed: {error}");
        if let Err(problem) = engine.window_command(
            messenger,
            WindowCommand::ExtensionRequestFailed {
                request: request.to_owned(),
                error: error.to_owned(),
            },
        ) {
            log::debug!("extension request {request}'s failure wasn't delivered: {problem}");
        }
    }

    pub(crate) fn sync_extension_windows_now(&self) {
        let Some(engine) = self.engine() else {
            return;
        };
        if !engine.is_started() || self.is_shutting_down() {
            return;
        }
        let state = self.store().snapshot();
        self.sync_extension_windows(&state, &engine);
    }

    fn extension_focused_window(&self, state: &BrowserState) -> Option<WindowId> {
        let platform = self.platform_focus_window();
        if platform.is_none() && !self.has_key_utility() {
            return None;
        }
        platform
            .filter(|id| {
                state
                    .window(id.as_str())
                    .is_some_and(|window| window.kind.has_tabs())
            })
            .or_else(|| crate::menu_bridge::focused_window(state))
    }

    pub(crate) fn sync_extension_windows(
        &self,
        state: &BrowserState,
        engine: &Arc<dyn BrowserEngine>,
    ) {
        if !engine.presents_extension_windows() || self.bridge.lock().extension_windows.applying {
            return;
        }
        let focused = self.extension_focused_window(state);
        let platform_focused = self.platform_focus_window();
        let mut orphaned: Vec<String> = Vec::new();
        let mut changed: Vec<(WindowId, ExtensionWindow, Vec<String>)> = {
            let mut bridge = self.bridge.lock();
            let now = std::time::Instant::now();
            bridge.extension_windows.done.retain(|_, pending| {
                pending.retain(|waiting| !waiting.expired(now));
                !pending.is_empty()
            });
            let attached: Vec<WindowId> = bridge.windows.lefts();
            bridge
                .extension_windows
                .sent
                .retain(|window, _| attached.contains(window));
            let gone: Vec<WindowId> = bridge
                .extension_windows
                .done
                .keys()
                .filter(|window| state.window(window.as_str()).is_none())
                .cloned()
                .collect();
            for window in gone {
                if let Some(pending) = bridge.extension_windows.done.remove(&window) {
                    orphaned.extend(pending.into_iter().map(|done| done.request));
                }
            }
            bridge
                .windows
                .iter()
                .filter(|(_, engine_window)| !bridge.closing_windows.contains_key(engine_window))
                .filter_map(|(id, engine_window)| {
                    let window = state
                        .window(id.as_str())
                        .filter(|window| window.kind.has_tabs())?;
                    let (tabs, pinned) = engine_tab_order(state, window, &bridge.tabs);
                    let wanted = ExtensionWindow {
                        engine_window: *engine_window,
                        tabs,
                        pinned,
                        focused: focused.as_ref() == Some(id),
                        state: bridge
                            .extension_windows
                            .looks
                            .get(id)
                            .copied()
                            .unwrap_or_else(|| saved_look(window)),
                        active: window
                            .active_tab()
                            .and_then(|tab| bridge.tabs.by_left(tab).copied()),
                    };
                    let done: Vec<String> = bridge
                        .extension_windows
                        .done
                        .get(id)
                        .into_iter()
                        .flatten()
                        .filter(|pending| {
                            pending.settled_by(wanted.state, platform_focused.as_ref() == Some(id))
                        })
                        .map(|pending| pending.request.clone())
                        .collect();
                    (bridge.extension_windows.sent.get(id) != Some(&wanted) || !done.is_empty())
                        .then(|| (id.clone(), wanted, done))
                })
                .collect()
        };
        for request in orphaned {
            self.fail_extension_request(engine.as_ref(), &request, "the window closed");
        }
        changed.sort_by_key(|(_, wanted, done)| (!done.is_empty(), !wanted.focused));
        for (window, wanted, done) in changed {
            let sent = engine.window_command(
                wanted.engine_window,
                WindowCommand::ExtensionWindow {
                    tabs: wanted.tabs.clone(),
                    focused: wanted.focused,
                    state: wanted.state,
                    done: done.clone(),
                    active: wanted.active,
                    pinned: wanted.pinned,
                },
            );
            match sent {
                Ok(()) => {
                    ardia_telemetry::counts::count("extension_windows_synced");
                    let mut bridge = self.bridge.lock();
                    if let Some(pending) = bridge.extension_windows.done.get_mut(&window) {
                        pending.retain(|waiting| !done.contains(&waiting.request));
                        if pending.is_empty() {
                            bridge.extension_windows.done.remove(&window);
                        }
                    }
                    bridge.extension_windows.sent.insert(window, wanted);
                }
                Err(problem) => {
                    ardia_telemetry::counts::count("extension_window_sync_failures");
                    log::debug!("{window} wasn't described to extensions: {problem}");
                }
            }
        }
    }

    pub(crate) fn announce_extension_window_closing(
        &self,
        window: &WindowId,
        engine_window: EngineWindowId,
        engine: &dyn BrowserEngine,
    ) {
        self.bridge.lock().extension_windows.sent.remove(window);
        if !engine.presents_extension_windows() {
            return;
        }
        if let Err(problem) =
            engine.window_command(engine_window, WindowCommand::ExtensionWindowClosing)
        {
            log::debug!("{window}'s closing wasn't told to extensions: {problem}");
        }
    }

    pub(crate) fn announce_vanished_extension_windows(
        &self,
        state: &BrowserState,
        engine: &Arc<dyn BrowserEngine>,
    ) {
        if !engine.presents_extension_windows() {
            return;
        }
        let vanishing: Vec<(WindowId, EngineWindowId)> = {
            let bridge = self.bridge.lock();
            bridge
                .windows
                .iter()
                .filter(|(window, engine_window)| {
                    state.window(window.as_str()).is_none()
                        && !bridge.closing_windows.contains_key(engine_window)
                })
                .map(|(window, engine_window)| (window.clone(), *engine_window))
                .collect()
        };
        for (window, engine_window) in vanishing {
            self.announce_extension_window_closing(&window, engine_window, engine.as_ref());
        }
    }
}

#[cfg(test)]
#[path = "extension_windows_tests.rs"]
pub(crate) mod tests;
