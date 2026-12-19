#![allow(dead_code)]

use std::sync::Arc;

use ardia_engine::NativeViewHandle;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserState, NewTab, TabId, WindowId};
use ardia_ui::sidebar::motion_clock;
use ardia_ui::window::native_views::NativeViews;
use ardia_ui::window::viewports::ViewportReport;
use ardia_ui::{
    BrowserWindowView, MockUiHost, OpenWindowTarget, UiHost, bind_global_keybindings,
    open_browser_window,
};
use gpui::{Bounds, Pixels, TestAppContext, VisualTestContext, WindowHandle};

pub mod primary_keys {
    const MAC: bool = ardia_state::platform::Platform::current().is_mac();

    pub const FOCUS_URL: &str = if MAC { "cmd-l" } else { "ctrl-l" };
    pub const ALT_Y: &str = if MAC { "cmd-alt-y" } else { "ctrl-alt-y" };
}

pub struct SteppedClock;

impl SteppedClock {
    pub fn start() -> Self {
        motion_clock::step_by_hand();
        Self
    }
}

impl Drop for SteppedClock {
    fn drop(&mut self) {
        motion_clock::run_freely();
    }
}

pub struct Opened {
    pub host: Arc<MockUiHost>,
    pub window: WindowId,
    pub handle: WindowHandle<BrowserWindowView>,
}

impl Opened {
    pub fn launch(
        cx: &mut TestAppContext,
        kind: WindowKind,
        url: &str,
        prepare: impl FnOnce(&MockUiHost),
    ) -> Opened {
        cx.update(bind_global_keybindings);
        let host = MockUiHost::fresh();
        let window = host.open_window(kind, Some(url)).expect("a window");
        prepare(&host);
        let shared: Arc<dyn UiHost> = host.clone();
        let handle = cx
            .update(|cx| {
                open_browser_window(
                    shared,
                    OpenWindowTarget {
                        window_id: window.clone(),
                        ..OpenWindowTarget::default()
                    },
                    cx,
                )
            })
            .expect("the window opens")
            .downcast::<BrowserWindowView>()
            .expect("a browser window");
        handle
            .update(cx, |_, window, _| window.activate_window())
            .expect("the window is open");
        cx.run_until_parked();
        Opened {
            host,
            window,
            handle,
        }
    }

    pub fn state(&self) -> Arc<BrowserState> {
        self.host.store().snapshot()
    }

    pub fn active_tab(&self) -> Option<TabId> {
        self.state()
            .active_tab(self.window.as_str())
            .map(|tab| tab.id.clone())
    }

    pub fn active(&self) -> TabId {
        self.active_tab().expect("an active tab")
    }

    pub fn new_tab(&self, cx: &mut TestAppContext, url: &str) -> TabId {
        let outcome = self
            .host
            .store()
            .dispatch(Action::NewTab {
                window: self.window.clone(),
                tab: NewTab {
                    url: Some(url.to_owned()),
                    background: true,
                    ..NewTab::default()
                },
            })
            .expect("a new tab");
        cx.run_until_parked();
        outcome.tab.expect("a tab id")
    }

    pub fn act(&self, cx: &mut TestAppContext, action: Action) {
        self.host.dispatch(action);
        cx.run_until_parked();
    }

    pub fn redraw(&self, cx: &mut TestAppContext) {
        self.handle
            .update(cx, |_, window, cx| {
                window.refresh();
                cx.notify();
            })
            .expect("the window is open");
        cx.run_until_parked();
    }

    pub fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..3 {
            motion_clock::advance(ardia_theme::motion::duration::LONG);
            self.redraw(cx);
        }
    }

    pub fn visual(&self, cx: &mut TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.handle.into(), cx)
    }

    pub fn bounds(&self, cx: &mut TestAppContext, selector: &str) -> Option<Bounds<Pixels>> {
        let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.visual(cx).debug_bounds(selector)
    }

    pub fn drawn(&self, cx: &mut TestAppContext, selector: &str) -> Bounds<Pixels> {
        self.bounds(cx, selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
    }

    pub fn report(&self, cx: &mut TestAppContext) -> ViewportReport {
        self.handle
            .read_with(cx, |view, _| view.viewport_report())
            .expect("the window is open")
    }
}

pub fn handle_of(raw: usize) -> NativeViewHandle {
    NativeViewHandle(raw as *mut std::ffi::c_void)
}

pub fn owner_of(cx: &mut TestAppContext, raw: usize) -> Option<gpui::WindowId> {
    cx.read(|cx| NativeViews::owner_of(handle_of(raw), cx))
}
