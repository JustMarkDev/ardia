use std::collections::HashMap;
use std::sync::Arc;

use ardia_engine::{EngineBackend, EngineTabId, NativeWindowHandle, Rect};
use ardia_platform::popup::{Dismissal, PageAirspace, PopupPolicy, PopupState};
use ardia_platform::{HostWindowHandle, OsKind};
use ardia_state::shortcuts::Modifiers;
use ardia_state::{TabId, WindowId};
use ardia_ui::NativeMenuItem;
use ardia_ui::native_popover::PopoverEvent;
use futures::channel::mpsc::UnboundedReceiver;

use crate::AppCoordinator;

#[cfg(test)]
mod conformance;
#[cfg(test)]
mod fake;

pub(crate) type MenuAnswer = Box<dyn FnOnce(Option<String>) + Send>;
pub(crate) type MenuBounds = Option<gpui::Bounds<gpui::Pixels>>;

pub trait PopupHostBridge: PopupPolicy {
    fn observe_menus(&self) {}

    fn popup_menu(&self, _items: &[NativeMenuItem], _bounds: MenuBounds, answer: MenuAnswer) {
        answer(None);
    }

    fn prepare_popovers(&self) -> bool {
        self.native_popovers()
    }

    fn show_popover(&self, _json: &str) -> Option<UnboundedReceiver<PopoverEvent>> {
        None
    }

    fn update_popover(&self, _json: &str) {}
    fn close_popover(&self) {}

    fn page_surface(&self, _window: &gpui::Window) -> Option<HostWindowHandle> {
        None
    }

    fn watch_keys(
        &self,
        _owner: HostWindowHandle,
        _handle: gpui::AnyWindowHandle,
        _cx: &gpui::App,
    ) {
    }

    fn watch_pointer(
        &self,
        _owner: HostWindowHandle,
        _handle: gpui::AnyWindowHandle,
        _cx: &gpui::App,
    ) {
    }

    fn hold_page(&self, _app: &AppCoordinator, _window: &WindowId) {}
    fn release_page(&self, _window: &WindowId) {}
    fn forget_window(&self, _app: &AppCoordinator, _window: &WindowId) {}

    fn pointer_from_bottom(&self, _app: &AppCoordinator, _tab: &TabId) -> Option<f64> {
        None
    }

    fn switcher_keys_held(&self, binding: Modifiers) -> bool;

    fn settle_utility(
        &self,
        window: &mut gpui::Window,
        kind: ardia_ui::UtilityWindowKind,
        floating: bool,
    ) {
        crate::host_window::settle_utility_level(window, kind, floating);
    }
}

pub struct NativePopupHostBridge;

impl PopupPolicy for NativePopupHostBridge {
    fn os(&self) -> OsKind {
        OsKind::current()
    }

    fn native_popovers(&self) -> bool {
        crate::native_popover::available()
    }
}

#[cfg(test)]
thread_local! {
    static TEST_BRIDGE: std::cell::RefCell<Option<Arc<dyn PopupHostBridge>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
struct TestBridgeGuard(Option<Arc<dyn PopupHostBridge>>);

#[cfg(test)]
impl Drop for TestBridgeGuard {
    fn drop(&mut self) {
        let _ = TEST_BRIDGE.try_with(|slot| slot.replace(self.0.take()));
    }
}

#[cfg(test)]
fn install_test_bridge(bridge: Arc<dyn PopupHostBridge>) -> TestBridgeGuard {
    TestBridgeGuard(TEST_BRIDGE.with(|slot| slot.replace(Some(bridge))))
}

pub(crate) fn with_bridge<T>(body: impl FnOnce(&dyn PopupHostBridge) -> T) -> T {
    #[cfg(test)]
    if let Some(bridge) = TEST_BRIDGE.with_borrow(Clone::clone) {
        return body(&*bridge);
    }
    body(&NativePopupHostBridge)
}

pub fn install(app: &Arc<AppCoordinator>) {
    crate::menu_tracking::register(app);
    with_bridge(|host| host.observe_menus());
}

pub fn menu_open() -> bool {
    crate::menu_tracking::is_tracking()
}

pub fn switcher_keys_held(app: &AppCoordinator, binding: Modifiers) -> bool {
    crate::synthetic_input::enabled()
        || app
            .linux_page_keys_held(binding)
            .unwrap_or_else(|| with_bridge(|host| host.switcher_keys_held(binding)))
}

pub fn native_menus() -> bool {
    with_bridge(|host| host.native_menus())
}

pub fn native_popovers(background: bool) -> bool {
    !background && with_bridge(|host| host.native_popovers())
}

pub fn popup_menu(items: &[NativeMenuItem], bounds: MenuBounds, answer: MenuAnswer) {
    with_bridge(|host| host.popup_menu(items, bounds, answer));
}

pub fn app_window_surface(
    window: &gpui::Window,
    handle: gpui::AnyWindowHandle,
    cx: &gpui::App,
) -> Option<(NativeWindowHandle, Rect)> {
    let owner = with_bridge(|host| {
        let owner = host.page_surface(window)?;
        host.watch_keys(owner, handle, cx);
        host.watch_pointer(owner, handle, cx);
        Some(owner)
    })?;
    let size = window.viewport_size();
    Some((
        NativeWindowHandle(owner.as_ptr()),
        Rect::new(
            0.0,
            0.0,
            f64::from(f32::from(size.width)),
            f64::from(f32::from(size.height)),
        ),
    ))
}

pub fn needs_page_holes(backend: EngineBackend) -> bool {
    let os = match backend {
        EngineBackend::Windows => OsKind::Windows,
        EngineBackend::Linux => OsKind::Linux,
        EngineBackend::Mac | EngineBackend::Mock => return false,
    };
    PageAirspace::for_os(os).needs_holes()
}

#[derive(Default)]
pub(crate) struct OverlayHolds {
    generation: u64,
    windows: HashMap<WindowId, u64>,
}

impl OverlayHolds {
    pub(crate) fn current(&self, window: &WindowId) -> Option<u64> {
        self.windows.get(window).copied()
    }

    fn hold(&mut self, window: WindowId) {
        self.windows.entry(window).or_insert_with(|| {
            self.generation = self.generation.wrapping_add(1);
            self.generation
        });
    }
}

pub fn dismiss_overlay(
    app: &AppCoordinator,
    window: &WindowId,
    generation: u64,
    cx: &mut gpui::App,
) {
    let app = app.weak();
    let window = window.clone();
    let carried = crate::counted::carried();
    cx.defer(move |cx| {
        let _counting = carried.enter();
        let Some(app) = app.upgrade() else {
            return;
        };
        let handle = {
            let bridge = app.bridge.lock();
            if bridge.overlay_holds.current(&window) != Some(generation)
                || bridge.popups.contains_key(&window)
            {
                return;
            }
            bridge.gpui.get(&window).copied()
        };
        if let Some(handle) = handle
            && app
                .store()
                .snapshot()
                .window(window.as_str())
                .is_some_and(|w| !w.chrome.command_bar.open && w.chrome.popover.is_none())
        {
            let _ = handle.update(cx, |_, window, cx| {
                if let Some(focus) = window.focused(cx) {
                    focus.dispatch_action(&ardia_ui::keybindings::Dismiss, window, cx);
                }
            });
        }
    });
}

pub fn set_page_inert(app: &AppCoordinator, window: WindowId, inert: bool) {
    with_bridge(|host| {
        if !host.airspace().needs_holes() {
            return;
        }
        {
            let mut bridge = app.bridge.lock();
            if inert {
                bridge.overlay_holds.hold(window.clone());
            } else {
                bridge.overlay_holds.windows.remove(&window);
            }
            bridge.mirror_escape_facts(&window);
        }
        if inert {
            host.hold_page(app, &window);
        } else {
            host.release_page(&window);
        }
    });
}

pub fn forget_window(app: &AppCoordinator, window: &WindowId) {
    {
        let mut bridge = app.bridge.lock();
        bridge.overlay_holds.windows.remove(window);
        bridge.mirror_escape_facts(window);
        bridge.page_presses.remove(window);
    }
    with_bridge(|host| host.forget_window(app, window));
}

impl AppCoordinator {
    pub(crate) fn hold_wanted_pages(&self) {
        with_bridge(|host| {
            if host.airspace() != PageAirspace::ShapedWithPressHook {
                return;
            }
            let wanted: Vec<_> = self
                .bridge
                .lock()
                .overlay_holds
                .windows
                .keys()
                .cloned()
                .collect();
            for window in wanted {
                host.hold_page(self, &window);
            }
        });
    }

    pub(crate) fn dismiss_popup_on_escape(
        &self,
        window: &WindowId,
        extension: Option<EngineTabId>,
        chrome: &ardia_state::windows::WindowChrome,
        generation: Option<u64>,
    ) -> Option<bool> {
        let target = with_bridge(|host| {
            host.escape(PopupState {
                command_bar: chrome.command_bar.open,
                extension: extension.is_some(),
                popover: chrome.popover.is_some(),
                overlay: generation,
            })
        });
        match target {
            Dismissal::CommandBar => return Some(false),
            Dismissal::Extension => self.defer_popup_close(window, extension?),
            Dismissal::Popover => {
                let expected = chrome.popover_generation;
                let window = window.clone();
                self.post(move |app| {
                    if app
                        .store()
                        .snapshot()
                        .window(window.as_str())
                        .is_some_and(|w| {
                            w.chrome.popover.is_some() && w.chrome.popover_generation == expected
                        })
                    {
                        app.dispatch_quietly(ardia_state::Action::SetPopover {
                            window,
                            popover: None,
                        });
                    }
                });
            }
            Dismissal::Overlay(generation) => {
                self.effect(crate::coordinator::ShellEffect::DismissOverlay {
                    window: window.clone(),
                    generation,
                })
            }
            Dismissal::Pass => return None,
        }
        Some(true)
    }

    pub(crate) fn defer_popup_close(&self, window: &WindowId, tab: EngineTabId) {
        let window = window.clone();
        self.post(move |app| {
            if app
                .bridge
                .lock()
                .popups
                .get(&window)
                .is_some_and(|popup| popup.engine_tab == tab)
            {
                app.close_popup(&window);
            }
        });
    }
}

#[cfg(any(windows, test))]
pub(crate) fn slot_distance(frame: Rect, point: (i32, i32), scale: f64) -> Option<f64> {
    crate::page_overlays::distance_from_bottom(
        (f64::from(point.0), f64::from(point.1)),
        (frame.x, frame.y, frame.width, frame.height),
        true,
    )
    .map(|distance| distance / scale)
}

pub fn plain_escape(escape: bool, repeat: bool, modified: impl FnOnce() -> bool) -> bool {
    escape && !repeat && !modified()
}
