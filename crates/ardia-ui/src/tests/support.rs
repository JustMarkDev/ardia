use std::sync::Arc;
use std::time::Duration;

use ardia_engine::NativeViewHandle;
use ardia_state::downloads::Download;
use ardia_state::model::{Orientation, TabLayout, TabPin};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::{Popover, WindowKind};
use ardia_state::{
    Action, BrowserState, GroupId, GroupPatch, NewTab, PageUpdate, ProfileId, TabId, WindowId,
};
use ardia_theme::ProfileColor;
use gpui::{
    AppContext, Bounds, Modifiers, MouseButton, Pixels, Point, SharedString, TestAppContext,
    VisualTestContext, WindowHandle, point, px,
};

use crate::mock::MockUiHost;
use crate::msg::Msg;
use crate::settings::SettingsWindowView;
use crate::settings::subpages::Sheet;
use crate::window::browser_window::{BrowserWindowView, PAGE_FOCUS_RETRY};
use crate::{
    OpenWindowTarget, UiHost, bind_global_keybindings, open_browser_window, open_settings_window,
};

pub fn chord(keys: &str) -> String {
    chord_on(ardia_state::shortcuts::Platform::current(), keys)
}

pub fn split_enter(platform: ardia_state::shortcuts::Platform) -> &'static str {
    if platform.is_mac() {
        "alt-enter"
    } else {
        "alt-shift-enter"
    }
}

pub fn chord_on(platform: ardia_state::shortcuts::Platform, keys: &str) -> String {
    if platform.is_mac() {
        return keys.to_owned();
    }
    keys.split(' ')
        .map(|stroke| {
            if stroke.contains("cmd-") {
                stroke.replace("ctrl-", "super-").replace("cmd-", "ctrl-")
            } else {
                stroke.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn mac_chords_press_the_keys_their_shortcuts_bind_on_windows_and_linux() {
    use ardia_state::shortcuts::Platform;
    assert_eq!(chord_on(Platform::Mac, "cmd-t ctrl-tab"), "cmd-t ctrl-tab");
    for platform in [Platform::Windows, Platform::Linux] {
        assert_eq!(chord_on(platform, "cmd-t"), "ctrl-t");
        assert_eq!(
            chord_on(platform, "ctrl-cmd-m shift-cmd-["),
            "super-ctrl-m shift-ctrl-["
        );
        assert_eq!(
            chord_on(platform, "ctrl-backspace escape"),
            "ctrl-backspace escape"
        );
        assert_eq!(chord_on(platform, "cmd--"), "ctrl--");
    }
}

pub trait MacGlass {
    fn composite_mac_glass(&mut self, composites: bool);
}

impl MacGlass for VisualTestContext {
    fn composite_mac_glass(&mut self, composites: bool) {
        self.set_composites_liquid_glass(composites);
        self.set_composites_visual_effects(true);
        self.update(|window, _| {
            window.set_background_appearance(if composites {
                gpui::WindowBackgroundAppearance::LiquidGlass
            } else {
                crate::window::chrome_background()
            });
        });
    }
}

pub trait OpenWindow<V> {
    fn with_view<C: AppContext, R>(
        &self,
        cx: &mut C,
        update: impl FnOnce(&mut V, &mut gpui::Window, &mut gpui::Context<V>) -> R,
    ) -> R;

    fn read_view<C: AppContext, R>(&self, cx: &C, read: impl FnOnce(&V, &gpui::App) -> R) -> R;
}

impl<V: 'static + gpui::Render> OpenWindow<V> for WindowHandle<V> {
    #[track_caller]
    fn with_view<C: AppContext, R>(
        &self,
        cx: &mut C,
        update: impl FnOnce(&mut V, &mut gpui::Window, &mut gpui::Context<V>) -> R,
    ) -> R {
        self.update(cx, update).expect("the window is open")
    }

    #[track_caller]
    fn read_view<C: AppContext, R>(&self, cx: &C, read: impl FnOnce(&V, &gpui::App) -> R) -> R {
        self.read_with(cx, read).expect("the window is open")
    }
}

pub trait AnyWindow {
    fn with_view<C: AppContext, R>(
        &self,
        cx: &mut C,
        update: impl FnOnce(gpui::AnyView, &mut gpui::Window, &mut gpui::App) -> R,
    ) -> R;
}

impl AnyWindow for gpui::AnyWindowHandle {
    #[track_caller]
    fn with_view<C: AppContext, R>(
        &self,
        cx: &mut C,
        update: impl FnOnce(gpui::AnyView, &mut gpui::Window, &mut gpui::App) -> R,
    ) -> R {
        self.update(cx, update).expect("the window is open")
    }
}

pub trait InWindow {
    fn in_window<R>(
        &mut self,
        window: gpui::AnyWindowHandle,
        update: impl FnOnce(gpui::AnyView, &mut gpui::Window, &mut gpui::App) -> R,
    ) -> R;
}

impl<C: AppContext> InWindow for C {
    #[track_caller]
    fn in_window<R>(
        &mut self,
        window: gpui::AnyWindowHandle,
        update: impl FnOnce(gpui::AnyView, &mut gpui::Window, &mut gpui::App) -> R,
    ) -> R {
        self.update_window(window, update)
            .expect("the window is open")
    }
}

pub const FRAME: Duration = Duration::from_micros(16_667);

pub struct SteppedClock;

impl SteppedClock {
    pub fn start() -> SteppedClock {
        crate::sidebar::motion_clock::step_by_hand();
        SteppedClock
    }
}

impl Drop for SteppedClock {
    fn drop(&mut self) {
        crate::sidebar::motion_clock::run_freely();
    }
}

pub const CLICK_REACH: std::time::Duration = std::time::Duration::from_millis(200);

pub struct DrawnPlatform;

impl DrawnPlatform {
    pub fn on(cx: &mut TestAppContext, platform: ardia_state::platform::Platform) -> Self {
        cx.update(|cx| crate::platform::set(platform, cx));
        crate::window::caption_buttons::draw_as(Some(platform));
        Self
    }
}

impl Drop for DrawnPlatform {
    fn drop(&mut self) {
        crate::window::caption_buttons::draw_as(None);
    }
}

pub struct Browser {
    pub host: Arc<MockUiHost>,
    pub window: WindowId,
    pub handle: WindowHandle<BrowserWindowView>,
}

impl Browser {
    pub fn open(cx: &mut TestAppContext) -> Browser {
        Self::open_with(cx, |_| {})
    }

    pub fn open_on(cx: &mut TestAppContext, platform: ardia_state::platform::Platform) -> Browser {
        Self::open_on_with(cx, platform, |_| {})
    }

    pub fn open_on_with(
        cx: &mut TestAppContext,
        platform: ardia_state::platform::Platform,
        prepare: impl FnOnce(&MockUiHost),
    ) -> Browser {
        cx.update(|cx| crate::platform::set(platform, cx));
        Self::open_with(cx, prepare)
    }

    pub fn open_with(cx: &mut TestAppContext, prepare: impl FnOnce(&MockUiHost)) -> Browser {
        Self::open_kind(cx, WindowKind::Main, prepare)
    }

    pub fn open_kind(
        cx: &mut TestAppContext,
        kind: WindowKind,
        prepare: impl FnOnce(&MockUiHost),
    ) -> Browser {
        cx.update(bind_global_keybindings);
        let host = MockUiHost::fresh();
        let window = host
            .open_window(kind, Some("https://example.com/docs/start"))
            .expect("a window");
        prepare(&host);
        Self::show(cx, host, window)
    }

    pub fn reopened(self, cx: &mut TestAppContext) -> Browser {
        let doc = match self.state().to_session_value() {
            serde_json::Value::Object(doc) => doc,
            other => panic!("the saved session is not an object: {other}"),
        };
        let (data, dropped) = ardia_state::persistence::session::session_from_doc(
            doc,
            ardia_state::persistence::session::LoadOptions::default(),
        );
        assert_eq!(dropped, 0, "the saved session dropped rows on reopening");
        self.remove_window(cx);
        cx.update(bind_global_keybindings);
        let restored = BrowserState::from_session(data, ardia_state::store::now_ms());
        assert!(
            restored.window(self.window.as_str()).is_some(),
            "the window comes back"
        );
        let host = MockUiHost::new(Arc::new(ardia_state::BrowserStore::in_memory(
            restored,
            ardia_state::ids::IdGen::with_launch("reopened"),
        )));
        Self::show(cx, host, self.window)
    }

    pub(super) fn show(
        cx: &mut TestAppContext,
        host: Arc<MockUiHost>,
        window: WindowId,
    ) -> Browser {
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
        Browser {
            host,
            window,
            handle,
        }
    }

    pub fn state(&self) -> Arc<BrowserState> {
        self.host.store().snapshot()
    }

    pub fn act(&self, cx: &mut TestAppContext, action: Action) {
        self.host.dispatch(action);
        cx.run_until_parked();
    }

    pub fn patch(&self, cx: &mut TestAppContext, patch: SettingsPatch) {
        self.act(
            cx,
            Action::UpdateSettings {
                patch,
                from_sync: false,
            },
        );
    }

    pub fn update<R>(
        &self,
        cx: &mut TestAppContext,
        update: impl FnOnce(
            &mut BrowserWindowView,
            &mut gpui::Window,
            &mut gpui::Context<BrowserWindowView>,
        ) -> R,
    ) -> R {
        self.handle.update(cx, update).expect("the window is open")
    }

    pub fn activate_tab(&self, cx: &mut TestAppContext, tab: &TabId) {
        self.act(cx, Action::ActivateTab { tab: tab.clone() });
    }

    pub fn set_pin(&self, cx: &mut TestAppContext, tab: &TabId, pin: Option<TabPin>) {
        let tab = tab.clone();
        self.act(cx, Action::SetPin { tab, pin });
    }

    pub fn split_tabs(&self, cx: &mut TestAppContext, tabs: Vec<TabId>, orientation: Orientation) {
        self.act(cx, Action::SplitTabs { tabs, orientation });
    }

    pub fn switch_profile(&self, cx: &mut TestAppContext, profile: &ProfileId) {
        let window = self.window.clone();
        let profile = profile.clone();
        self.act(cx, Action::SwitchProfile { window, profile });
    }

    pub fn set_tab_layout(&self, cx: &mut TestAppContext, layout: TabLayout) {
        let window = Some(self.window.clone());
        self.act(cx, Action::SetTabLayout { window, layout });
    }

    pub fn toggle_sidebar(&self, cx: &mut TestAppContext) {
        let window = self.window.clone();
        self.act(cx, Action::ToggleSidebar { window });
    }

    pub fn create_profile(&self, cx: &mut TestAppContext, name: &str, color: Option<ProfileColor>) {
        let name = name.into();
        self.act(
            cx,
            Action::CreateProfile {
                name,
                color,
                icon: None,
            },
        );
    }

    pub fn update_page(&self, cx: &mut TestAppContext, tab: &TabId, update: PageUpdate) {
        let tab = tab.clone();
        self.act(cx, Action::UpdatePage { tab, update });
    }

    pub fn set_popover(&self, cx: &mut TestAppContext, popover: Option<Popover>) {
        let window = self.window.clone();
        self.act(cx, Action::SetPopover { window, popover });
    }

    pub fn open_peek(
        &self,
        cx: &mut TestAppContext,
        url: impl Into<String>,
        source: Option<TabId>,
    ) {
        let (window, url) = (self.window.clone(), url.into());
        self.act(
            cx,
            Action::OpenPeek {
                window,
                url,
                source,
            },
        );
    }

    pub fn select_tabs(&self, cx: &mut TestAppContext, tabs: Vec<TabId>) {
        let window = self.window.clone();
        self.act(cx, Action::SelectTabs { window, tabs });
    }

    pub fn pin_tabs(&self, cx: &mut TestAppContext, tabs: Vec<TabId>, pin: Option<TabPin>) {
        self.act(cx, Action::PinTabs { tabs, pin });
    }

    pub fn create_group(&self, cx: &mut TestAppContext, tabs: Vec<TabId>, name: impl Into<String>) {
        let name = name.into();
        self.act(cx, Action::CreateGroup { tabs, name });
    }

    pub fn group_tabs(
        &self,
        cx: &mut TestAppContext,
        tabs: Vec<TabId>,
        name: impl Into<String>,
        pinned: bool,
    ) {
        let name = name.into();
        self.act(cx, Action::GroupTabs { tabs, name, pinned });
    }

    pub fn update_group(&self, cx: &mut TestAppContext, group: &GroupId, patch: GroupPatch) {
        let group = group.clone();
        self.act(cx, Action::UpdateGroup { group, patch });
    }

    pub fn close_tabs(&self, cx: &mut TestAppContext, tabs: Vec<TabId>) {
        let last_closes_window = false;
        self.act(
            cx,
            Action::CloseTabs {
                tabs,
                last_closes_window,
            },
        );
    }

    pub fn sleep_tabs(&self, cx: &mut TestAppContext, tabs: Vec<TabId>) {
        self.act(cx, Action::SleepTabs { tabs });
    }

    pub fn upsert_download(&self, cx: &mut TestAppContext, download: Download) {
        let download = Box::new(download);
        self.act(cx, Action::UpsertDownload { download });
        self.land_downloads(cx);
    }

    pub fn land_downloads(&self, cx: &mut TestAppContext) {
        self.redraw(cx);
        crate::sidebar::header_room::land_downloads(&self.window);
        self.redraw(cx);
    }

    pub fn profile(&self) -> ProfileId {
        self.state()
            .window(self.window.as_str())
            .expect("window")
            .profile_id
            .clone()
    }

    pub fn remove_window(&self, cx: &mut TestAppContext) {
        self.update(cx, |_, window, _| window.remove_window());
        cx.run_until_parked();
    }

    pub fn new_tab(&self, cx: &mut TestAppContext, url: &str) -> TabId {
        let tab = self.dispatch_new_tab(url);
        cx.run_until_parked();
        tab
    }

    pub fn dispatch_new_tab(&self, url: &str) -> TabId {
        let outcome = self
            .host
            .store()
            .dispatch(Action::NewTab {
                window: self.window.clone(),
                tab: NewTab {
                    url: Some(url.to_owned()),
                    ..NewTab::default()
                },
            })
            .expect("a new tab");
        outcome.tab.expect("a tab id")
    }

    pub fn active(&self) -> TabId {
        self.state()
            .active_tab(self.window.as_str())
            .map(|t| t.id.clone())
            .expect("an active tab")
    }

    pub fn tab_count(&self) -> usize {
        self.state().view_tabs(self.window.as_str(), None).len()
    }

    pub fn open_history_by_keyboard(&self, cx: &mut TestAppContext) {
        let keys = if cx.read(crate::platform::current).is_mac() {
            "cmd-y"
        } else {
            "cmd-h"
        };
        self.keys(cx, keys);
    }

    pub fn tab_to_app_menu(&self, cx: &mut TestAppContext, keys: &str) -> bool {
        let button = self.drawn(cx, "app-menu");
        (0..40).any(|_| {
            self.keys(cx, keys);
            self.bounds(cx, "focus-ring")
                .is_some_and(|ring| button.contains(&ring.center()))
        })
    }

    pub fn press_and_release(&self, cx: &mut TestAppContext, key: &'static str) {
        self.keys(cx, key);
        let mut visual = self.visual(cx);
        visual.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).expect("an activation key"),
        });
        visual.run_until_parked();
    }

    pub fn keys(&self, cx: &mut TestAppContext, keys: &str) {
        let platform = cx.read(crate::platform::current);
        cx.simulate_keystrokes(self.handle.into(), &chord_on(platform, keys));
        cx.run_until_parked();
    }

    pub fn run(&self, cx: &mut TestAppContext, command: &'static str) {
        self.handle
            .update(cx, |_, window, cx| {
                window.dispatch_action(
                    Box::new(crate::keybindings::RunCommand {
                        id: command.into(),
                        shortcut_modifiers: None,
                    }),
                    cx,
                )
            })
            .expect("the window is open");
        cx.run_until_parked();
    }

    pub fn typed(&self, cx: &mut TestAppContext, text: &str) {
        cx.simulate_input(self.handle.into(), text);
        cx.run_until_parked();
    }

    pub fn view<R>(
        &self,
        cx: &mut TestAppContext,
        read: impl FnOnce(&BrowserWindowView) -> R,
    ) -> R {
        self.handle
            .read_with(cx, |view, _| read(view))
            .expect("the window is open")
    }

    pub fn visual(&self, cx: &mut TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.handle.into(), cx)
    }

    pub fn bounds(
        &self,
        cx: &mut TestAppContext,
        selector: &'static str,
    ) -> Option<Bounds<Pixels>> {
        let mut visual = VisualTestContext::from_window(self.handle.into(), cx);
        visual.run_until_parked();
        visual.debug_bounds(selector)
    }

    pub fn drawn(&self, cx: &mut TestAppContext, selector: &'static str) -> Bounds<Pixels> {
        self.bounds(cx, selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
    }

    pub fn open_peek_fully(&self, cx: &mut TestAppContext) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while self.view(cx, |view| view.peek_motion.motion().phase())
            != crate::content::peek_motion::PeekPhase::Open
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(8));
            self.handle
                .update(cx, |_, window, _| window.refresh())
                .expect("open");
            self.bounds(cx, "peek-overlay");
        }
    }

    pub fn settle_rows(&self, cx: &mut TestAppContext) {
        let frame = std::time::Duration::from_millis(16);
        let deadline = crate::sidebar::motion_clock::now() + Duration::from_secs(10);
        let window = self.window.as_str().to_owned();
        let mut last = self.bounds(cx, "new-tab-row");
        let mut still = 0;
        while still < 2 {
            assert!(
                crate::sidebar::motion_clock::now() < deadline,
                "the sidebar rows never came to rest"
            );
            if crate::sidebar::motion_clock::stepped() {
                crate::sidebar::motion_clock::advance(frame);
            } else {
                std::thread::sleep(frame);
            }
            self.handle
                .update(cx, |_, window, _| window.refresh())
                .expect("open");
            let now = self.bounds(cx, "new-tab-row");
            let moving = crate::sidebar::list_motion::in_motion(&window)
                || crate::sidebar::drag_motion::busy(&window)
                || crate::sidebar::pager::paging(&window)
                || crate::sidebar::pinned_grid::glide::in_motion(&window);
            still = if now == last && !moving { still + 1 } else { 0 };
            last = now;
        }
    }

    pub fn settle_tiles(&self, cx: &mut TestAppContext) {
        let frame = std::time::Duration::from_millis(16);
        self.redraw(cx);
        for _ in 0..60 {
            if !crate::sidebar::tile_transition::in_motion(self.window.as_str()) {
                return;
            }
            if crate::sidebar::motion_clock::stepped() {
                crate::sidebar::motion_clock::advance(frame);
            } else {
                std::thread::sleep(frame);
            }
            self.redraw(cx);
        }
        panic!("the top app sweep never came to rest");
    }

    pub fn strip_moving(&self) -> bool {
        crate::sidebar::strip_motion::with(&self.window, |m| {
            m.running(crate::sidebar::motion_clock::now())
        })
    }

    pub fn settle_strip(&self, cx: &mut TestAppContext) {
        assert!(
            crate::sidebar::motion_clock::stepped(),
            "settle_strip steps the motion clock; hold a SteppedClock first"
        );
        self.redraw(cx);
        let mut frames = 0;
        while self.strip_moving() {
            assert!(frames < 120, "the top strip never came to rest");
            crate::sidebar::motion_clock::advance(FRAME);
            self.redraw(cx);
            frames += 1;
        }
    }

    pub fn settle_split_motion(&self, cx: &mut TestAppContext) {
        assert!(
            crate::sidebar::motion_clock::stepped(),
            "settle_split_motion steps the motion clock; hold a SteppedClock first"
        );
        let rest = ardia_theme::motion::split_move()
            .max(crate::primitives::tokens::hover_fade::show())
            .max(crate::primitives::tokens::hover_fade::hide());
        self.redraw(cx);
        let mut waited = Duration::ZERO;
        while waited <= rest {
            crate::sidebar::motion_clock::advance(FRAME);
            self.redraw(cx);
            waited += FRAME;
        }
        assert!(
            !crate::content::split_view::split_moving(&self.window),
            "the split never came to rest"
        );
    }

    pub fn rest_strip(&self, cx: &mut TestAppContext) {
        if crate::sidebar::motion_clock::stepped() {
            self.settle_strip(cx);
            return;
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        self.redraw(cx);
        while self.strip_moving() {
            assert!(
                std::time::Instant::now() < deadline,
                "the top strip never came to rest"
            );
            std::thread::sleep(FRAME);
            self.redraw(cx);
        }
    }

    pub fn settle_peek(&self, cx: &mut TestAppContext) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while self.bounds(cx, "peek-overlay").is_some() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(8));
            self.handle
                .update(cx, |_, window, _| window.refresh())
                .expect("open");
        }
    }

    pub fn click(&self, cx: &mut TestAppContext, selector: &'static str) {
        self.click_with(cx, selector, gpui::Modifiers::none());
    }

    pub fn click_with(
        &self,
        cx: &mut TestAppContext,
        selector: &'static str,
        modifiers: gpui::Modifiers,
    ) {
        cx.executor().advance_clock(CLICK_REACH);
        self.redraw(cx);
        let bounds = self
            .bounds(cx, selector)
            .unwrap_or_else(|| panic!("{selector} is on screen"));
        let mut visual = VisualTestContext::from_window(self.handle.into(), cx);
        visual.simulate_click(bounds.center(), modifiers);
        visual.run_until_parked();
    }

    pub fn pick_from_menu(
        &self,
        cx: &mut TestAppContext,
        opener: &'static str,
        pick: Option<&str>,
    ) -> Vec<crate::host::NativeMenuItem> {
        self.host.set_menu_pick(Some(pick.map(str::to_owned)));
        let before = self.host.calls().len();
        self.click(cx, opener);
        cx.run_until_parked();
        self.host
            .calls()
            .into_iter()
            .skip(before)
            .find_map(|call| match call {
                crate::mock::HostCall::ShowMenu(items) => Some(items),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{opener} shows a native menu"))
    }

    pub fn click_at(&self, cx: &mut TestAppContext, at: gpui::Point<Pixels>) {
        cx.executor().advance_clock(CLICK_REACH);
        self.redraw(cx);
        let mut visual = VisualTestContext::from_window(self.handle.into(), cx);
        visual.simulate_click(at, gpui::Modifiers::none());
        visual.run_until_parked();
    }

    pub fn hold_makes(&self, cx: &mut TestAppContext, value: &str) {
        self.act(
            cx,
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set("tabHold", value),
                from_sync: false,
            },
        );
        self.redraw(cx);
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
}

pub fn outlast_page_focus_wait(cx: &mut TestAppContext) {
    cx.executor().advance_clock(
        crate::window::browser_window::PAGE_FOCUS_RESTORE_WINDOW
            + std::time::Duration::from_millis(50),
    );
}

pub fn tab_row_selector(tab: &TabId) -> &'static str {
    Box::leak(format!("tab-row:{tab}").into_boxed_str())
}

pub fn tab_row(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> Bounds<Pixels> {
    browser
        .bounds(cx, tab_row_selector(tab))
        .unwrap_or_else(|| panic!("row {tab:?} is on screen"))
}

pub fn creep(visual: &mut VisualTestContext, from: gpui::Point<Pixels>, to: gpui::Point<Pixels>) {
    let steps = (f32::from((to.y - from.y).abs()) / 2.0).ceil().max(1.0) as usize;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let at = gpui::point(from.x, from.y + (to.y - from.y) * t);
        visual.simulate_mouse_move(at, gpui::MouseButton::Left, gpui::Modifiers::none());
        visual.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
}

pub fn release(visual: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    visual.simulate_mouse_up(at, gpui::MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
}

struct OtherWindow;

impl gpui::Render for OtherWindow {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        gpui::div()
    }
}

pub fn other_window(cx: &mut TestAppContext) -> gpui::AnyWindowHandle {
    cx.add_window(|_, _| OtherWindow).into()
}

pub fn activate(cx: &mut TestAppContext, window: gpui::AnyWindowHandle) {
    cx.update(|cx| {
        window
            .update(cx, |_, window, _| window.activate_window())
            .expect("the window is open")
    });
    cx.run_until_parked();
}

pub fn bring_forward(cx: &mut TestAppContext, window: gpui::AnyWindowHandle) -> bool {
    let alive = cx.update(|cx| crate::bring_forward_utility(window, true, cx));
    cx.run_until_parked();
    alive
}

pub fn active_profile(browser: &Browser) -> ProfileId {
    browser
        .state()
        .tab(browser.active().as_str())
        .unwrap()
        .profile_id
        .clone()
}

pub fn advance_frames(browser: &Browser, cx: &mut TestAppContext, count: usize) {
    for _ in 0..count {
        cx.executor().advance_clock(FRAME);
        cx.update_window(browser.handle.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
        })
        .expect("the window is open");
        cx.run_until_parked();
    }
}

pub fn apply_settings(browser: &Browser, cx: &mut TestAppContext, patch: SettingsPatch) {
    browser.act(
        cx,
        Action::UpdateSettings {
            patch,
            from_sync: false,
        },
    );
}

pub fn apply_settings_and_redraw(browser: &Browser, cx: &mut TestAppContext, patch: SettingsPatch) {
    browser.act(
        cx,
        Action::UpdateSettings {
            patch,
            from_sync: false,
        },
    );
    browser.redraw(cx);
}

pub fn bar_open(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.view(cx, |view| view.panel().is_open())
}

pub fn bounds(v: &mut VisualTestContext, sel: &str) -> Bounds<Pixels> {
    v.update(|w, _| w.debug_bounds(sel))
        .unwrap_or_else(|| panic!("{sel}"))
}

pub fn default_profile(host: &MockUiHost) -> ardia_state::ProfileId {
    ardia_state::ProfileId::from(host.store().snapshot().settings.default_profile_id.clone())
}

pub fn dot_selector(profile: &ProfileId) -> &'static str {
    Box::leak(format!("profile-dot:{}", profile.as_str()).into_boxed_str())
}

pub fn float_the_sidebar(browser: &Browser, cx: &mut TestAppContext) {
    browser.keys(cx, "cmd-s");
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.snap_dock(0.0);
            view.handle(crate::msg::Msg::EdgeHover(true), window, cx);
            view.peek.snap(1.0);
        })
        .expect("open");
    browser.redraw(cx);
}

pub fn handle_of(raw: usize) -> NativeViewHandle {
    NativeViewHandle(raw as *mut std::ffi::c_void)
}

pub fn hover(visual: &mut VisualTestContext, at: Point<Pixels>) {
    for _ in 0..3 {
        visual.simulate_mouse_move(at, MouseButton::Left, gpui::Modifiers::none());
        visual.run_until_parked();
    }
}

pub fn settle_motion(visual: &mut VisualTestContext) {
    crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(
        crate::sidebar::drag_motion::SETTLE_TIMEOUT_MS,
    ));
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
}

pub fn id_selector(prefix: &str, id: &str) -> &'static str {
    Box::leak(format!("{prefix}:{id}").into_boxed_str())
}

pub fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

pub fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.0
}

pub fn open_settings(
    cx: &mut TestAppContext,
) -> (Arc<MockUiHost>, WindowHandle<SettingsWindowView>) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = settings_window(cx, shared);
    cx.run_until_parked();
    (host, handle)
}

pub fn settings_window(
    cx: &mut TestAppContext,
    host: Arc<dyn UiHost>,
) -> WindowHandle<SettingsWindowView> {
    cx.update(|cx| open_settings_window(host, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window")
}

pub struct Telemetry {
    pub dir: std::path::PathBuf,
    pub on: Option<ardia_telemetry::consent::Consent>,
    pub scope: ardia_telemetry::scope::Entered,
}

pub fn start_telemetry(tag: &str, install_id: &str) -> Telemetry {
    let scope = ardia_telemetry::scope::isolated();
    let dir = std::env::temp_dir().join(format!("ardia-ui-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(
        dir.join("telemetry.json"),
        serde_json::json!({"version": 2, "sharing": true, "installId": install_id, "decidedAt": 1, "askDoneAt": 1, "epoch": tag}).to_string(),
    )
    .expect("doc");
    let _ = ardia_telemetry::client::start(ardia_telemetry::Config {
        data_dir: dir.clone(),
        info: ardia_telemetry::AppInfo {
            isolated: true,
            ..ardia_telemetry::AppInfo::default()
        },
        url: None,
        poster: None,
        continuing: true,
        launch_props: serde_json::Map::new(),
    });
    let on = ardia_telemetry::consent_now();
    assert!(on.is_some(), "sharing is on for this test");
    Telemetry { dir, on, scope }
}

pub fn order(browser: &Browser) -> Vec<TabId> {
    browser
        .state()
        .window(browser.window.as_str())
        .map(|w| w.tab_ids.clone())
        .unwrap_or_default()
}

pub fn page_full_screen(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, on: bool) {
    browser.act(
        cx,
        Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                fullscreen: Some(on),
                ..PageUpdate::default()
            },
        },
    );
    for _ in 0..3 {
        browser.redraw(cx);
        cx.executor()
            .advance_clock(crate::window::page_full_screen::DRAW_TIMEOUT);
    }
    cx.run_until_parked();
    browser.redraw(cx);
}

pub fn page_holds_focus(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> bool {
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.natives
                .focus_handle(tab, cx)
                .is_some_and(|handle| handle.is_focused(window))
        })
        .expect("the window is open")
}

pub fn peeking(browser: &Browser) -> bool {
    browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .chrome
        .sidebar_peeking
}

pub fn pin_of(browser: &Browser, tab: &TabId) -> Option<TabPin> {
    browser
        .state()
        .tab(tab.as_str())
        .and_then(|t| t.pin.clone())
}

pub fn popover(browser: &Browser) -> Option<Popover> {
    browser
        .state()
        .window(browser.window.as_str())
        .and_then(|w| w.chrome.popover.clone())
}

pub fn profile_of(browser: &Browser) -> ProfileId {
    browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .profile_id
        .clone()
}

pub fn remove_default_containers(browser: &Browser, cx: &mut TestAppContext) {
    let profile = browser.state().profile_order[0].clone();
    let containers = browser
        .state()
        .profile(profile.as_str())
        .expect("profile")
        .containers
        .clone();
    for container in containers {
        browser.act(
            cx,
            Action::DeleteContainer {
                profile: profile.clone(),
                container: container.id,
            },
        );
    }
}

pub fn retry_frames() -> usize {
    (PAGE_FOCUS_RETRY.as_micros() / FRAME.as_micros()) as usize + 3
}

pub fn row_selector(tab: &TabId) -> &'static str {
    Box::leak(format!("tab-row:{}", tab.as_str()).into_boxed_str())
}

pub fn send_and_park(browser: &Browser, cx: &mut TestAppContext, msg: Msg) {
    browser
        .handle
        .update(cx, |view, window, cx| view.handle(msg, window, cx))
        .expect("the window is open");
    cx.run_until_parked();
}

pub fn send_msg(browser: &Browser, cx: &mut TestAppContext, msg: Msg) {
    browser
        .handle
        .update(cx, |view, window, cx| view.handle(msg, window, cx))
        .expect("the window is open");
}

pub fn send_settings_command(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    command: &str,
) {
    let command = SharedString::from(command.to_owned());
    handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::Command(command), window, cx)
        })
        .expect("open");
    cx.run_until_parked();
}

pub fn setting(
    browser: &Browser,
    cx: &mut TestAppContext,
    key: &str,
    value: impl Into<serde_json::Value>,
) {
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set(key, value.into()),
            from_sync: false,
        },
    );
    browser.redraw(cx);
}

pub fn settle(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..30 {
        std::thread::sleep(FRAME);
        cx.executor().advance_clock(FRAME);
        cx.run_until_parked();
        browser.redraw(cx);
    }
}

pub fn sheet(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>) -> Option<Sheet> {
    handle
        .read_with(cx, |view, _| view.sub.sheet.clone())
        .expect("open")
}

pub fn shown(
    cx: &mut TestAppContext,
    window: gpui::AnyWindowHandle,
    selector: &'static str,
) -> bool {
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.run_until_parked();
    visual.debug_bounds(selector).is_some()
}

pub fn sleep_frames(browser: &Browser, cx: &mut TestAppContext, count: usize) {
    for _ in 0..count {
        std::thread::sleep(FRAME);
        cx.executor().advance_clock(FRAME);
        cx.update_window(browser.handle.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
        })
        .expect("the window is open");
        cx.run_until_parked();
    }
}

pub fn swipe_event(
    at: gpui::Point<gpui::Pixels>,
    dx: f32,
    phase: gpui::ScrollPhase,
) -> gpui::ScrollEvent {
    gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(point(px(dx), px(0.))),
        gesture_phase: phase,
        ..gpui::ScrollEvent::default()
    }
}

pub fn tab_selector(prefix: &str, tab: &TabId) -> &'static str {
    Box::leak(format!("{prefix}:{}", tab.as_str()).into_boxed_str())
}

pub fn top_strip(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::SetTabLayout {
            window: Some(browser.window.clone()),
            layout: TabLayout::Top,
        },
    );
    browser
}

pub fn window_of(browser: &Browser, state: &BrowserState) -> ardia_state::windows::BrowserWindow {
    state
        .window(browser.window.as_str())
        .map(|w| w.as_ref().clone())
        .expect("window")
}

pub fn rebuilds_per_frame(browser: &Browser, cx: &mut TestAppContext, frames: usize) -> Vec<u64> {
    (0..frames)
        .map(|_| {
            let before = crate::sidebar::tab_row::rows_built();
            if crate::sidebar::motion_clock::stepped() {
                crate::sidebar::motion_clock::advance(FRAME);
            } else {
                std::thread::sleep(FRAME);
            }
            cx.executor().advance_clock(FRAME);
            cx.update_window(browser.handle.into(), |_, window, cx| {
                window.simulate_next_frame(cx);
            })
            .expect("the window is open");
            cx.run_until_parked();
            crate::sidebar::tab_row::rows_built() - before
        })
        .collect()
}

pub fn click_selector(
    cx: &mut TestAppContext,
    window: gpui::AnyWindowHandle,
    selector: &'static str,
) {
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.run_until_parked();
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"));
    visual.simulate_click(bounds.center(), Modifiers::none());
    visual.run_until_parked();
}

pub fn bar_titles(browser: &Browser) -> Vec<String> {
    let state = browser.state();
    let tree = state.bookmarks_of(&active_profile(browser)).unwrap();
    tree.children(tree.bar().as_str())
        .iter()
        .map(|id| tree.get(id.as_str()).unwrap().title().to_owned())
        .collect()
}
