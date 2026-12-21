use std::sync::Arc;

use ardia_state::model::{Orientation, TabPin};
use ardia_state::settings::SettingsPatch;
use ardia_state::tabs::FindState;
use ardia_state::windows::{Popover, WindowKind};
use ardia_state::{Action, PageUpdate, TabId, WindowId};
use gpui::{Focusable, Modifiers, TestAppContext, VisualTestContext, WindowHandle};

use super::support::{Browser, CLICK_REACH, OpenWindow, chord, release};
use crate::little_ardia::LittleArdiaWindowView;
use crate::mock::{HostCall, MockUiHost};
use crate::{OpenWindowTarget, UiHost, open_little_ardia_window};

struct Little {
    host: Arc<MockUiHost>,
    id: WindowId,
    handle: WindowHandle<LittleArdiaWindowView>,
}

impl Little {
    fn open(cx: &mut TestAppContext) -> Self {
        Self::open_with(cx, Some("https://news.example/story"), |_, _| {})
    }

    fn open_with(
        cx: &mut TestAppContext,
        url: Option<&str>,
        prepare: impl FnOnce(&MockUiHost, &WindowId),
    ) -> Self {
        cx.update(crate::bind_global_keybindings);
        let host = MockUiHost::fresh();
        let id = host
            .open_window(WindowKind::LittleArdia, url)
            .expect("little");
        prepare(&host, &id);
        let shared: Arc<dyn UiHost> = host.clone();
        let target = OpenWindowTarget {
            window_id: id.clone(),
            ..Default::default()
        };
        let handle = cx
            .update(|cx| open_little_ardia_window(shared, target, cx))
            .expect("opens")
            .downcast::<LittleArdiaWindowView>()
            .expect("view");
        handle.with_view(cx, |_, w, _| w.activate_window());
        cx.run_until_parked();
        Self { host, id, handle }
    }

    fn state(&self) -> Arc<ardia_state::BrowserState> {
        self.host.store().snapshot()
    }

    fn tab(&self) -> TabId {
        self.state()
            .active_tab(self.id.as_str())
            .expect("tab")
            .id
            .clone()
    }

    fn find(&self) -> FindState {
        let tab = self.tab();
        self.state()
            .tab(tab.as_str())
            .expect("tab")
            .live
            .find
            .clone()
    }

    fn keys(&self, cx: &mut TestAppContext, keys: &str) {
        cx.simulate_keystrokes(self.handle.into(), &chord(keys));
        cx.run_until_parked();
    }

    fn typed(&self, cx: &mut TestAppContext, text: &str) {
        cx.simulate_input(self.handle.into(), text);
        cx.run_until_parked();
    }

    fn panel_open(&self, cx: &mut TestAppContext) -> bool {
        self.handle.read_view(cx, |v, _| v.panel().is_open())
    }

    fn alive(&self) -> bool {
        self.state().window(self.id.as_str()).is_some()
    }
}

fn count_quit(calls: &[HostCall]) -> usize {
    calls
        .iter()
        .filter(|c| matches!(c, HostCall::AppCommand { command, .. } if command == "std:quit:"))
        .count()
}

fn count_settings(calls: &[HostCall]) -> usize {
    calls
        .iter()
        .filter(|c| {
            matches!(
                c,
                HostCall::Utility(crate::host::UtilityWindowKind::Settings)
            )
        })
        .count()
}

fn open_tab(cx: &mut TestAppContext) -> (Browser, TabId) {
    let b = Browser::open(cx);
    let t = b.active();
    (b, t)
}

fn patch_setting(host: &MockUiHost, key: &str, value: impl Into<serde_json::Value>) {
    let patch = SettingsPatch::new().set(key, value.into());
    host.dispatch(Action::UpdateSettings {
        patch,
        from_sync: false,
    });
}

fn with_shortcuts_on(
    cx: &mut TestAppContext,
    platform: ardia_state::platform::Platform,
    shortcuts: serde_json::Value,
) -> Browser {
    Browser::open_on_with(cx, platform, |host| {
        patch_setting(host, "shortcuts", shortcuts)
    })
}

fn set_setting(
    b: &Browser,
    cx: &mut TestAppContext,
    key: &str,
    value: impl Into<serde_json::Value>,
) {
    patch_setting(&b.host, key, value);
    cx.run_until_parked();
}

fn set_popover(b: &Browser, cx: &mut TestAppContext, cmd: impl Into<String>) {
    b.set_popover(cx, Some(Popover::Custom(cmd.into())));
}

fn find_of(b: &Browser, tab: &TabId) -> FindState {
    b.state().tab(tab.as_str()).expect("tab").live.find.clone()
}

fn find_focused(b: &Browser, cx: &mut TestAppContext) -> bool {
    b.handle
        .with_view(cx, |v, w, cx| v.find_input.focus_handle(cx).is_focused(w))
}

fn run_command(b: &Browser, cx: &mut TestAppContext, cmd: &str) {
    b.handle.with_view(cx, |v, w, cx| v.run_command(cmd, w, cx));
    cx.run_until_parked();
}

fn split_two(b: &Browser, cx: &mut TestAppContext) -> (TabId, TabId) {
    let (first, second) = (b.active(), b.new_tab(cx, "https://second.example"));
    b.split_tabs(
        cx,
        vec![first.clone(), second.clone()],
        Orientation::Horizontal,
    );
    b.activate_tab(cx, &first);
    (first, second)
}

fn start_pane_drag(b: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    use crate::content::pane_drag::{PaneButtonLook, press};
    use crate::scale::px;
    use gpui::{MouseButton, MouseDownEvent, point};
    let look = PaneButtonLook {
        size: 30.0,
        radius: 7.0,
        glyph: crate::primitives::icons::Icon::Split,
        glyph_size: 13.0,
        fill: gpui::black(),
        ink: gpui::white(),
    };
    let down = MouseDownEvent {
        button: MouseButton::Left,
        position: point(px(400.), px(20.)),
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    };
    b.handle
        .with_view(cx, |_, w, cx| press(tab.clone(), look, &down, w, cx));
    cx.run_until_parked();
    let mut v = b.visual(cx);
    v.simulate_mouse_move(
        point(px(1100.), px(400.)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    v.run_until_parked();
    assert!(b.bounds(cx, "pane-drag-ghost").is_some());
}

fn page_fs_action(tab: &TabId, on: bool) -> Action {
    let update = PageUpdate {
        fullscreen: Some(on),
        ..Default::default()
    };
    Action::UpdatePage {
        tab: tab.clone(),
        update,
    }
}

fn page_fs(b: &Browser, cx: &mut TestAppContext, tab: &TabId, on: bool) {
    b.act(cx, page_fs_action(tab, on));
    b.redraw(cx);
}

fn window_full(b: &Browser, cx: &mut TestAppContext) -> bool {
    b.handle.with_view(cx, |_, w, _| w.is_fullscreen())
}

#[gpui::test]
fn the_quit_shortcut_dispatches_through_the_browser_window(cx: &mut TestAppContext) {
    use ardia_state::platform::Platform;
    for platform in Platform::ALL {
        let b = Browser::open_on(cx, platform);
        b.host.take_calls();
        let key = if platform.is_mac() {
            "cmd-q"
        } else {
            "ctrl-shift-q"
        };
        b.keys(cx, key);
        assert_eq!(
            count_quit(&b.host.take_calls()),
            usize::from(!platform.is_mac()),
            "{platform:?}"
        );
    }
}

#[gpui::test]
fn desktop_quit_settings_and_command_bar_shortcuts_on_windows_and_linux(cx: &mut TestAppContext) {
    use ardia_state::platform::Platform;
    for platform in [Platform::Windows, Platform::Linux] {
        let b = with_shortcuts_on(
            cx,
            platform,
            serde_json::json!({"std:quit:": ["q", "command", "option"]}),
        );
        b.host.take_calls();
        b.keys(cx, "ctrl-shift-q");
        assert_eq!(count_quit(&b.host.take_calls()), 0, "{platform:?}");
        b.keys(cx, "ctrl-alt-q");
        assert_eq!(count_quit(&b.host.take_calls()), 1, "{platform:?}");

        let b = with_shortcuts_on(
            cx,
            platform,
            serde_json::json!({"openSettings": ["q", "command", "shift"]}),
        );
        b.host.take_calls();
        b.keys(cx, "ctrl-shift-q");
        let calls = b.host.take_calls();
        assert_eq!(
            (count_quit(&calls), count_settings(&calls)),
            (0, 1),
            "{platform:?}"
        );

        let b = Browser::open_on(cx, platform);
        b.host.take_calls();
        b.keys(cx, "ctrl-,");
        assert!(
            count_settings(&b.host.take_calls()) == 1 && !b.view(cx, |v| v.panel().is_open()),
            "{platform:?}"
        );
        b.keys(cx, "ctrl-t");
        assert!(b.view(cx, |v| v.panel().is_open()), "{platform:?}");
        b.keys(cx, "escape");
        b.keys(cx, "ctrl-l");
        assert!(b.view(cx, |v| v.panel().is_open()), "{platform:?}");
        let before = b.state().window_order.len();
        b.keys(cx, "ctrl-n");
        assert_eq!(b.state().window_order.len(), before + 1, "{platform:?}");
    }
}

#[gpui::test]
fn the_ctrl_tab_switcher_stays_open_through_shift_and_commits_when_ctrl_goes_up(
    cx: &mut TestAppContext,
) {
    use ardia_state::platform::Platform;
    for platform in [Platform::Windows, Platform::Linux] {
        let b = Browser::open_on(cx, platform);
        set_setting(&b, cx, "tabSwitcherOrder", "inOrder");
        let first = b.active();
        for i in 0..3 {
            b.new_tab(cx, &format!("https://switch{i}.example/"));
        }
        b.activate_tab(cx, &first);
        let set_mods = |cx: &mut TestAppContext, mods: Modifiers| {
            let mut v = b.visual(cx);
            v.simulate_modifiers_change(mods);
            v.run_until_parked();
        };
        let win = b.window.as_str().to_owned();
        let mut mods = Modifiers::control();
        set_mods(cx, mods);
        b.keys(cx, "ctrl-tab");
        assert!(crate::sidebar::tab_switcher::is_open(&win), "{platform:?}");
        mods.shift = true;
        set_mods(cx, mods);
        assert!(crate::sidebar::tab_switcher::is_open(&win), "{platform:?}");
        set_mods(cx, Modifiers::none());
        assert!(
            !crate::sidebar::tab_switcher::is_open(&win) && b.active() != first,
            "{platform:?}"
        );
    }
}

#[gpui::test]
fn every_close_route_closes_a_loaded_new_tab_home_beside_a_sleeping_pin(cx: &mut TestAppContext) {
    for route in [
        LastTabClose::CommandW,
        LastTabClose::FileMenu,
        LastTabClose::CloseButton,
        LastTabClose::MiddleClick,
    ] {
        let (b, pin) = open_tab(cx);
        set_setting(&b, cx, "newTabOpens", "page");
        set_setting(&b, cx, "newTabUrl", "https://home.example/");
        b.act(
            cx,
            Action::SetPin {
                tab: pin.clone(),
                pin: Some(TabPin::TILE),
            },
        );
        let page = b.new_tab(cx, "https://page.example/");
        b.act(
            cx,
            Action::CloseTabs {
                tabs: vec![pin],
                last_closes_window: false,
            },
        );
        let first = close_with(&b, cx, &page, route);
        assert!(first.tab_gone && first.window_kept, "{route:?}");
        let home = b.active();
        assert_ne!(home, page, "{route:?}");
        assert!(
            b.state().is_empty_card_tab(&b.state().tabs[&home]),
            "{route:?}"
        );
        let choice = b.host.new_tab_home(&b.window);
        b.act(
            cx,
            Action::Navigate {
                tab: home.clone(),
                input: choice.url.clone().unwrap(),
            },
        );
        b.host.opened_new_tab_home(&home, &choice);
        b.act(
            cx,
            Action::UpdatePage {
                tab: home.clone(),
                update: PageUpdate {
                    url: choice.url,
                    loading: Some(false),
                    ..Default::default()
                },
            },
        );
        let second = close_with(&b, cx, &home, route);
        assert!(
            second.tab_gone && !second.window_kept,
            "{route:?} closes the window on the untouched home"
        );
    }
}

#[gpui::test]
fn close_tab_dismisses_command_bar_and_keeps_window_when_appropriate(cx: &mut TestAppContext) {
    let b = Browser::open(cx);
    b.new_tab(cx, "https://two.example");
    run_command(&b, cx, "focusCommandBar");
    assert!(b.view(cx, |v| v.panel().is_open() && !v.panel().is_hero()));
    b.keys(cx, "cmd-w");
    assert!(b.tab_count() == 2 && !b.view(cx, |v| v.panel().is_open()));
    b.keys(cx, "cmd-w");
    assert_eq!(b.tab_count(), 1);

    let (b, tab) = open_tab(cx);
    set_setting(&b, cx, "newTabOpens", "commandBar");
    assert!(b.state().leaves_empty_window(&tab));
    run_command(&b, cx, "closeTab");
    let s = b.state();
    assert!(s.tab(tab.as_str()).is_none() && s.window(b.window.as_str()).is_some());

    let (b, pinned) = open_tab(cx);
    b.set_pin(cx, &pinned, Some(TabPin::Row));
    let page = b.new_tab(cx, "https://page.example");
    b.activate_tab(cx, &page);
    b.sleep_tabs(cx, vec![pinned]);
    run_command(&b, cx, "closeTab");
    let s = b.state();
    assert!(s.tab(page.as_str()).is_none() && s.window(b.window.as_str()).is_some());
}

#[gpui::test]
fn cmd_w_on_the_last_tab_of_a_private_window_leaves_it_empty_behind_the_command_bar(
    cx: &mut TestAppContext,
) {
    let private = Browser::open_kind(cx, WindowKind::Incognito, |host| {
        patch_setting(host, "newTabOpens", "commandBar");
    });
    let tab = private.active();
    assert!(private.state().leaves_empty_window(&tab));
    private.keys(cx, "cmd-w");
    let s = private.state();
    assert!(s.tab(tab.as_str()).is_none());
    assert!(s.window(private.window.as_str()).is_some());

    let private = Browser::open_kind(cx, WindowKind::Incognito, |_| {});
    let tab = private.active();
    assert!(!private.state().leaves_empty_window(&tab));
    private.keys(cx, "cmd-w");
    assert!(private.state().window(private.window.as_str()).is_none());
}

#[derive(Clone, Copy, Debug)]
enum LastTabClose {
    CommandW,
    FileMenu,
    CloseButton,
    MiddleClick,
}

#[derive(Debug, PartialEq)]
struct AfterLastTab {
    tab_gone: bool,
    window_kept: bool,
    lands_on_new_tab: bool,
}

fn close_the_last_tab(
    cx: &mut TestAppContext,
    kind: WindowKind,
    keeps: bool,
    route: LastTabClose,
) -> AfterLastTab {
    let b = Browser::open_kind(cx, kind, |host| {
        patch_setting(host, "newTabOpens", "page");
        host.dispatch(Action::SetLastTabKeepsWindow { keeps });
    });
    let tab = b.active();
    close_with(&b, cx, &tab, route)
}

fn close_with(
    b: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
    route: LastTabClose,
) -> AfterLastTab {
    let tab = tab.clone();
    let press = |msg: crate::msg::Msg, cx: &mut TestAppContext| {
        b.handle.with_view(cx, |v, w, cx| v.handle(msg, w, cx));
        cx.run_until_parked();
    };
    match route {
        LastTabClose::CommandW => b.keys(cx, "cmd-w"),
        LastTabClose::FileMenu => run_command(b, cx, "closeTab"),
        LastTabClose::CloseButton => press(crate::msg::Msg::PressTabClose(tab.clone()), cx),
        LastTabClose::MiddleClick => {
            press(crate::msg::Msg::MiddlePressTab(tab.clone()), cx);
            press(
                crate::msg::Msg::MiddleReleaseTab {
                    tab: tab.clone(),
                    direct_close: true,
                },
                cx,
            );
        }
    }
    let s = b.state();
    let window_kept = s.window(b.window.as_str()).is_some();
    AfterLastTab {
        tab_gone: s.tab(tab.as_str()).is_none(),
        window_kept,
        lands_on_new_tab: window_kept
            && s.active_tab(b.window.as_str())
                .is_some_and(|t| s.is_empty_card_tab(t)),
    }
}

#[gpui::test]
fn every_way_of_closing_the_last_tab_keeps_the_window_when_the_engine_says_never(
    cx: &mut TestAppContext,
) {
    let kept = AfterLastTab {
        tab_gone: true,
        window_kept: true,
        lands_on_new_tab: true,
    };
    for kind in [WindowKind::Main, WindowKind::Incognito] {
        for route in [
            LastTabClose::CommandW,
            LastTabClose::FileMenu,
            LastTabClose::CloseButton,
            LastTabClose::MiddleClick,
        ] {
            assert_eq!(
                close_the_last_tab(cx, kind, true, route),
                kept,
                "{kind:?} {route:?} with close-window-with-last-tab set to Never"
            );
        }
        for route in [LastTabClose::CommandW, LastTabClose::FileMenu] {
            assert!(
                !close_the_last_tab(cx, kind, false, route).window_kept,
                "{kind:?} {route:?} closes the window under the default policy"
            );
        }
    }
}

#[gpui::test]
fn little_ardia_short_command_bar_result_opens_on_click(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let little = Little::open(cx);
    let tab = little.tab();
    let target = "https://little-target.test/";
    little.keys(cx, "cmd-l");
    little.typed(cx, target);
    little.keys(cx, "pagedown pageup");
    crate::sidebar::motion_clock::advance(CLICK_REACH);
    cx.executor().advance_clock(CLICK_REACH);
    little.handle.update(cx, |_, w, _| w.refresh()).unwrap();
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(little.handle.into(), cx);
    let list = visual.debug_bounds("command-suggestions-viewport").unwrap();
    let row = visual.debug_bounds("suggestion-0").unwrap();
    assert!(row.top() >= list.top() && row.bottom() <= list.bottom());
    visual.simulate_click(row.center(), Modifiers::none());
    visual.run_until_parked();
    assert!(!little.panel_open(cx));
    assert!(little.host.calls().into_iter().any(|call| matches!(
        call, HostCall::Navigate { tab: dest, input, .. } if dest == tab && input == target
    )));
}

#[gpui::test]
fn little_ardia_command_bar_and_escape_behaviors(cx: &mut TestAppContext) {
    let l = Little::open(cx);
    l.keys(cx, "cmd-l");
    assert!(l.panel_open(cx));
    l.keys(cx, "cmd-w");
    assert!(l.alive() && !l.panel_open(cx));

    let l = Little::open(cx);
    let raw = std::ptr::NonNull::<u64>::dangling().as_ptr() as *mut std::ffi::c_void;
    l.host
        .set_native_views(l.tab(), Some(ardia_engine::NativeViewHandle(raw)), None);
    l.handle.with_view(cx, |_, w, _| w.refresh());
    cx.run_until_parked();
    l.keys(cx, "cmd-l");
    assert!(l.panel_open(cx));
    l.keys(cx, "escape");
    let (focused, root) = l
        .handle
        .with_view(cx, |v, w, cx| (w.focused(cx), v.focus_handle(cx)));
    assert!(focused.is_some() && focused != Some(root));

    let blank = Little::open_with(cx, None, |_, _| {});
    let ready = blank.handle.with_view(cx, |v, w, cx| {
        v.panel().is_open() && v.panel().input.focus_handle(cx).is_focused(w)
    });
    assert!(ready);
    blank.keys(cx, "hello");
    let text = blank
        .handle
        .with_view(cx, |v, _, cx| v.panel().input.read(cx).text().to_owned());
    assert_eq!(text, "hello");
    blank.keys(cx, "escape");
    assert!(!blank.alive());

    let linked = Little::open_with(cx, None, |_, _| {});
    assert!(linked.panel_open(cx));
    let update = PageUpdate {
        url: Some("https://clicked.example/".into()),
        ..Default::default()
    };
    linked.host.dispatch(Action::UpdatePage {
        tab: linked.tab(),
        update,
    });
    cx.run_until_parked();
    assert!(!linked.panel_open(cx));

    let saved = linked
        .host
        .open_window(WindowKind::LittleArdia, Some("https://restored.example/"))
        .expect("saved");
    linked.host.dispatch(Action::CloseWindow { window: saved });
    linked.host.dispatch(Action::ReopenClosed { window: None });
    let s = linked.state();
    let reopened = s
        .windows
        .values()
        .find(|w| {
            w.kind == WindowKind::LittleArdia
                && s.active_tab(w.id.as_str())
                    .is_some_and(|t| t.url == "https://restored.example/")
        })
        .expect("reopened");
    assert!(!reopened.chrome.command_bar.open);

    let full = Little::open_with(cx, Some("https://full.example/"), |h, id| {
        h.dispatch(Action::SetFullScreen {
            window: id.clone(),
            on: true,
            display: None,
        });
    });
    full.keys(cx, "escape");
    assert!(full.alive());
}

#[gpui::test]
fn little_ardia_find_shortcuts_selection_and_menu(cx: &mut TestAppContext) {
    let l = Little::open(cx);
    let tab = l.tab();
    l.keys(cx, "cmd-f");
    assert!(l.find().open);
    let mut v = VisualTestContext::from_window(l.handle.into(), cx);
    v.run_until_parked();
    assert!(v.debug_bounds("find-bar").is_some());
    l.typed(cx, "docs");
    assert!(l.find().query == "docs" && l.find().count == Some(3));
    l.keys(cx, "escape");
    assert!(!l.find().open && l.alive());
    l.keys(cx, "cmd-f");
    assert_eq!(l.find().count, Some(3));
    l.host.set_live_selection(tab, "story");
    l.keys(cx, "cmd-e");
    assert_eq!(l.find().query, "story");
    l.keys(cx, "alt-cmd-f");
    assert!(l.find().open && l.find().replace);

    let l = Little::open(cx);
    l.host.dispatch(Action::SetPopover {
        window: l.id.clone(),
        popover: Some(Popover::Custom("command:findAndReplace".into())),
    });
    cx.run_until_parked();
    assert!(l.find().open && l.find().replace);
    assert!(
        l.handle
            .update(cx, |v, w, cx| v.find.input.focus_handle(cx).is_focused(w))
            .expect("open")
    );
    assert_eq!(
        l.state().window(l.id.as_str()).unwrap().chrome.popover,
        None
    );
}

#[gpui::test]
fn main_window_find_shortcuts_selection_replace_and_menu(cx: &mut TestAppContext) {
    let (b, tab) = open_tab(cx);
    b.keys(cx, "cmd-f");
    b.typed(cx, "old");
    b.keys(cx, "escape");
    b.keys(cx, "cmd-e");
    assert!(!find_of(&b, &tab).open);
    let rect = crate::site::model::SelectionRect {
        x: 0.0,
        y: 0.0,
        width: 10.0,
        height: 10.0,
    };
    let text = format!("  {}  ", "x".repeat(600));
    b.host.set_page_selection(
        tab.clone(),
        Some(crate::site::model::PageSelection { text, rect }),
    );
    b.keys(cx, "cmd-e");
    let f = find_of(&b, &tab);
    assert!(f.open && f.query == "x".repeat(500));

    let (b, tab) = open_tab(cx);
    b.host.set_live_selection(tab.clone(), "  typed words  ");
    b.keys(cx, "cmd-e");
    let f = find_of(&b, &tab);
    assert!(f.open && f.query == "typed words" && f.count == Some(3));

    let (b, tab) = open_tab(cx);
    b.keys(cx, "cmd-f");
    b.typed(cx, "docs");
    assert_eq!(find_of(&b, &tab).count, Some(3));
    b.keys(cx, "escape");
    assert_eq!(find_of(&b, &tab).count, None);
    b.keys(cx, "cmd-f");
    let f = find_of(&b, &tab);
    assert!(f.open && f.query == "docs" && f.count == Some(3));
    b.host.set_live_selection(tab.clone(), "docs");
    b.keys(cx, "escape");
    b.keys(cx, "cmd-e");
    assert_eq!(find_of(&b, &tab).count, Some(3));
    b.keys(cx, "alt-cmd-f");
    let f = find_of(&b, &tab);
    assert!(f.open && f.replace && f.count == Some(3));
    let searches = || {
        b.host
            .calls()
            .into_iter()
            .filter(|c| matches!(c, HostCall::Find { query, .. } if query == "docs"))
            .count()
    };
    let before = searches();
    b.keys(cx, "cmd-f");
    let f = find_of(&b, &tab);
    assert!(f.open && !f.replace && f.query == "docs" && searches() == before + 1);
    b.keys(cx, "alt-cmd-f");
    assert!(find_of(&b, &tab).replace);
    b.keys(cx, "cmd-g");
    assert!(find_of(&b, &tab).replace);

    let (b, tab) = open_tab(cx);
    set_popover(&b, cx, "command:findInPage");
    assert!(find_of(&b, &tab).open && find_focused(&b, cx));
}

#[gpui::test]
fn find_in_inactive_split_pane_and_background_tab(cx: &mut TestAppContext) {
    let b = Browser::open(cx);
    let (first, second) = split_two(&b, cx);
    let find = FindState {
        open: true,
        query: "q".into(),
        ..Default::default()
    };
    b.act(
        cx,
        Action::SetFind {
            tab: second.clone(),
            find,
        },
    );
    cx.executor().advance_clock(CLICK_REACH);
    b.redraw(cx);
    let bar = b.drawn(cx, "find-bar-pane");
    let close = gpui::point(
        bar.right() - crate::scale::px(17.),
        bar.top() + crate::scale::px(crate::content::find_bar::FIND_HEIGHT / 2.),
    );
    let mut v = b.visual(cx);
    v.simulate_click(close, Modifiers::none());
    v.run_until_parked();
    assert!(!find_of(&b, &second).open && b.active() == first);

    let b = Browser::open(cx);
    let bg = b.active();
    let front = b.new_tab(cx, "https://front.example/");
    assert_eq!(b.active(), front);
    let aim = |cx: &mut TestAppContext, cmd| {
        set_popover(&b, cx, format!("command:{cmd}:{}", bg.as_str()))
    };
    aim(cx, "findInPage");
    let f = find_of(&b, &bg);
    assert!(
        f.open
            && !f.replace
            && !find_of(&b, &front).open
            && b.active() == front
            && !find_focused(&b, cx)
    );
    aim(cx, "findAndReplace");
    assert!(find_of(&b, &bg).replace && !find_of(&b, &front).open);
    b.host.set_live_selection(bg.clone(), "picked words");
    aim(cx, "useSelectionForFind");
    cx.run_until_parked();
    assert!(find_of(&b, &bg).query == "picked words" && !find_of(&b, &front).open);
    assert!(
        b.handle
            .update(cx, |v, _, cx| v.find_input.read(cx).text().is_empty())
            .expect("open")
    );
}

#[gpui::test]
fn empty_pane_and_pinned_folder_panel_keys(cx: &mut TestAppContext) {
    use ardia_state::splits::SplitSide;
    use gpui::{KeyDownEvent, KeyUpEvent, Keystroke};
    let open_empty = |b: &Browser, cx: &mut TestAppContext, side| {
        b.act(
            cx,
            Action::OpenSplitPane {
                window: b.window.clone(),
                side,
                url: None,
            },
        );
        b.settle_split_motion(cx);
        b.active()
    };
    let _clock = super::support::SteppedClock::start();
    let b = Browser::open(cx);
    let empty = open_empty(&b, cx, SplitSide::Right);
    b.typed(cx, "abc");
    b.keys(cx, "escape");
    let esc = Keystroke::parse("escape").expect("key");
    let mut v = b.visual(cx);
    for _ in 0..2 {
        v.simulate_event(KeyDownEvent {
            keystroke: esc.clone(),
            is_held: true,
            prefer_character_input: false,
        });
    }
    v.run_until_parked();
    assert!(b.state().tab(empty.as_str()).is_some());
    v.simulate_event(KeyUpEvent { keystroke: esc });
    v.run_until_parked();
    b.keys(cx, "escape");
    assert!(b.state().tab(empty.as_str()).is_none());

    let b = Browser::open(cx);
    for i in 0..14 {
        b.new_tab(cx, &format!("https://match-{i}.example/"));
    }
    let empty = open_empty(&b, cx, SplitSide::Bottom);
    b.typed(cx, "match");
    b.redraw(cx);
    let mut v = b.visual(cx);
    let shown = (0..64)
        .take_while(|i| {
            v.update(|w, _| w.debug_bounds(&format!("split-empty-item-{i}")))
                .is_some()
        })
        .count();
    let (picked, ranked) = b.view(cx, |view| {
        let pane = view.split_empty.panes.get(&empty).expect("pane");
        let ids = view
            .state
            .split_of(empty.as_str())
            .map_or(Vec::new(), |s| s.tab_ids());
        let ranked =
            crate::content::split_empty::ranked(&pane.panel.result.items, &ids, &pane.typed())
                .iter()
                .map(|s| s.key())
                .collect::<Vec<_>>();
        (pane.picked.clone(), ranked)
    });
    assert!(
        shown > 0 && ranked.len() > shown,
        "{shown} of {}",
        ranked.len()
    );
    b.keys(cx, "up");
    let after = b.view(cx, |v| {
        v.split_empty
            .panes
            .get(&empty)
            .and_then(|p| p.picked.clone())
    });
    assert!(
        after != picked && ranked.iter().position(|k| Some(k) == after.as_ref()) == Some(shown - 1)
    );

    let b = Browser::open(cx);
    let (a, c) = (
        b.new_tab(cx, "https://a.example/"),
        b.new_tab(cx, "https://b.example/"),
    );
    for tab in [&a, &c] {
        b.host.dispatch(Action::SetPin {
            tab: tab.clone(),
            pin: Some(TabPin::TILE),
        });
    }
    b.act(
        cx,
        Action::AddToTileFolder {
            tabs: vec![c],
            onto: a.clone(),
            before: None,
        },
    );
    let folder = b
        .state()
        .tab(a.as_str())
        .and_then(|t| t.pin.as_ref().and_then(TabPin::folder).cloned())
        .expect("folder");
    crate::sidebar::folders::toggle_folder_panel(b.window.clone(), folder.id, Some(b.active()));
    b.redraw(cx);
    assert!(b.bounds(cx, "folder-panel").is_some());
    b.keys(cx, "escape");
    assert!(b.bounds(cx, "folder-panel").is_none());
}

#[gpui::test]
fn pane_drag_ends_when_released_outside_or_hidden(cx: &mut TestAppContext) {
    let b = Browser::open(cx);
    let (first, second) = split_two(&b, cx);
    start_pane_drag(&b, cx, &first);
    let mut v = b.visual(cx);
    release(
        &mut v,
        gpui::point(crate::scale::px(-40.), crate::scale::px(-40.)),
    );
    assert!(b.bounds(cx, "pane-drag-layer").is_none());
    assert_eq!(
        b.state().split_of(first.as_str()).expect("split").tab_ids(),
        vec![first, second]
    );

    let b = Browser::open(cx);
    let (first, _) = split_two(&b, cx);
    let away = b.new_tab(cx, "https://away.example");
    b.activate_tab(cx, &first);
    start_pane_drag(&b, cx, &first);
    b.activate_tab(cx, &away);
    b.redraw(cx);
    b.activate_tab(cx, &first);
    b.redraw(cx);
    assert!(b.bounds(cx, "pane-drag-layer").is_none());
}

#[gpui::test]
fn page_full_screen_covers_draw_probes_and_private_windows(cx: &mut TestAppContext) {
    let draw_wait = crate::window::page_full_screen::DRAW_TIMEOUT;
    let (b, tab) = open_tab(cx);
    b.host.hold_covers();
    page_fs(&b, cx, &tab, true);
    assert!(!window_full(&b, cx));
    page_fs(&b, cx, &tab, false);
    b.host.release_covers();
    b.host.hold_covers();
    b.redraw(cx);
    assert!(!window_full(&b, cx));
    page_fs(&b, cx, &tab, true);
    b.host.release_covers();
    b.redraw(cx);
    assert!(window_full(&b, cx));

    let (b, tab) = open_tab(cx);
    b.host.leave_draw_probes_unanswered();
    page_fs(&b, cx, &tab, true);
    assert!(!window_full(&b, cx));
    cx.executor().advance_clock(draw_wait);
    b.redraw(cx);
    assert!(window_full(&b, cx));

    let private = Browser::open_kind(cx, WindowKind::Incognito, |_| {});
    let tab = private.active();
    page_fs(&private, cx, &tab, true);
    private.redraw(cx);
    assert!(window_full(&private, cx));

    let b = Browser::open(cx);
    let (first, second) = split_two(&b, cx);
    b.redraw(cx);
    b.host.hold_covers();
    page_fs(&b, cx, &first, true);
    let host = b.host.clone();
    let (left, right) = (page_fs_action(&first, false), page_fs_action(&second, true));
    b.host.before_covers_settle(move || {
        host.leave_draw_probes_unanswered();
        let _ = host.store().dispatch(left);
        let _ = host.store().dispatch(right);
    });
    b.host.release_covers();
    cx.run_until_parked();
    assert!(!window_full(&b, cx));
    let stale = b.host.uncovered();
    assert!(stale.len() == 1 && stale[0].0 == first, "{stale:?}");
    b.redraw(cx);
    assert!(!window_full(&b, cx));
    for _ in 0..3 {
        cx.executor().advance_clock(draw_wait);
        b.redraw(cx);
    }
    assert!(window_full(&b, cx) && b.host.uncovered() == stale);
}
