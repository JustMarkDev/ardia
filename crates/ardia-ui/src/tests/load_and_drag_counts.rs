use std::sync::Arc;

use ardia_state::Action;
use ardia_state::windows::WindowKind;
use gpui::{Modifiers, SharedString, TestAppContext, VisualTestContext, WindowHandle};

use super::support::{Browser, InWindow, OpenWindow};
use super::usage_sharing::{Sharing, sharing_on};
use crate::mock::HostCall;
use crate::mock::MockUiHost;
use crate::msg::Msg;
use crate::settings::SettingsWindowView;
use crate::window::browser_window::BrowserWindowView;
use crate::{OpenWindowTarget, UiHost, bind_global_keybindings, open_browser_window};

fn bar_loads(browser: &Browser) -> Vec<ardia_state::TabId> {
    browser
        .host
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            HostCall::BarLoad(tab) => Some(tab),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn an_address_opened_in_place_from_the_bar_is_a_bar_load_and_one_in_a_new_tab_is_not(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open_on(cx, ardia_state::platform::Platform::Mac);
    let tab = browser.active();
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "news.example");
    browser.keys(cx, "enter");
    cx.run_until_parked();
    assert_eq!(bar_loads(&browser), vec![tab.clone()]);
    browser.host.take_calls();
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "other.example");
    browser.keys(cx, "cmd-enter");
    cx.run_until_parked();
    assert_ne!(browser.active(), tab, "⌘Return opened a new tab");
    assert!(bar_loads(&browser).is_empty(), "{:?}", browser.host.calls());
}

fn open_view(
    host: &Arc<MockUiHost>,
    window: ardia_state::WindowId,
    cx: &mut TestAppContext,
) -> WindowHandle<BrowserWindowView> {
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| {
            open_browser_window(
                shared,
                OpenWindowTarget {
                    window_id: window,
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("the window opens")
        .downcast::<BrowserWindowView>()
        .expect("a browser window");
    cx.run_until_parked();
    handle
}

fn bar_open(handle: WindowHandle<BrowserWindowView>, cx: &mut TestAppContext) -> bool {
    handle.read_view(cx, |view, _| view.panel.is_open())
}

#[gpui::test]
fn the_new_tab_bar_shown_over_the_launch_window_is_counted_and_a_later_window_is_not(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("new-tab-bar-launch");
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.store()
        .dispatch(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("newTabOpens", "commandBar"),
            from_sync: false,
        })
        .expect("settings");
    let first = host
        .open_window(WindowKind::Main, None)
        .expect("a launch window");
    host.note_launch();
    let launch = open_view(&host, first, cx);
    assert!(bar_open(launch, cx), "the bar opens over the empty card");
    assert_eq!(sharing.take_one("new_tab_bar_launch_shows"), 1);
    let later = host
        .open_window(WindowKind::Main, None)
        .expect("a later window");
    let later = open_view(&host, later, cx);
    assert!(
        bar_open(later, cx),
        "the bar opens over the later empty card too"
    );
    assert_eq!(sharing.take_one("new_tab_bar_launch_shows"), 0);
}

#[gpui::test]
fn the_first_window_after_onboarding_is_not_a_launch_window(cx: &mut TestAppContext) {
    let sharing = sharing_on("new-tab-bar-after-onboarding");
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.store()
        .dispatch(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("newTabOpens", "commandBar"),
            from_sync: false,
        })
        .expect("settings");
    host.note_launch();
    let first = host
        .open_window(WindowKind::Main, None)
        .expect("the window onboarding opens");
    let first = open_view(&host, first, cx);
    assert!(bar_open(first, cx), "the bar opens over its empty card");
    assert_eq!(sharing.take_one("new_tab_bar_launch_shows"), 0);
}

fn pinch(visual: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>, phase: gpui::TouchPhase) {
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.update(|window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::Pinch(gpui::PinchEvent {
                position: at,
                delta: 0.0,
                modifiers: Modifiers::none(),
                phase,
                ..Default::default()
            }),
            cx,
        )
    });
    visual.run_until_parked();
}

fn open_peek(browser: &Browser, cx: &mut TestAppContext) {
    browser.open_peek(cx, "https://peek.example", None);
    browser.open_peek_fully(cx);
}

fn press(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    let bounds = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"));
    let mut visual = browser.visual(cx);
    visual.simulate_click(bounds.center(), Modifiers::none());
    visual.run_until_parked();
}

#[gpui::test]
fn a_peek_button_pressed_while_the_card_is_pinched_is_counted(cx: &mut TestAppContext) {
    let sharing = sharing_on("peek-mid-gesture");
    let browser = Browser::open(cx);
    open_peek(&browser, cx);
    press(&browser, cx, "peek-close");
    assert_eq!(sharing.take_one("peek_chrome_presses_mid_gesture"), 0);
    browser.settle_peek(cx);
    open_peek(&browser, cx);
    let card = browser.drawn(cx, "peek-card");
    let mut visual = browser.visual(cx);
    pinch(&mut visual, card.center(), gpui::TouchPhase::Started);
    assert!(browser.view(cx, |view| view.peek_motion.motion().mid_gesture()));
    press(&browser, cx, "peek-close");
    assert_eq!(sharing.take_one("peek_chrome_presses_mid_gesture"), 1);
}

#[gpui::test]
fn a_window_drag_handed_to_the_system_is_counted(cx: &mut TestAppContext) {
    let sharing = sharing_on("window-drags-native");
    let browser = Browser::open(cx);
    let handed = browser.update(cx, |_, window, _| {
        let mut handed = 0;
        crate::sidebar::header::hand_window_drag_to_system(window, |_| handed += 1);
        handed
    });
    assert_eq!(handed, 1);
    assert_eq!(sharing.take_one("window_drags_native"), 1);
}

fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn every_window_drag_goes_through_the_counted_hand_off() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&root, &mut files);
    let raw = [
        ".start_window_move(",
        "::start_window_move",
        ".start_held_window_move(",
        "::start_held_window_move",
    ]
    .map(|call| call.to_owned());
    let found: Vec<String> = files
        .iter()
        .filter(|file| !file.ends_with("sidebar/header.rs") && !file.ends_with(file!()))
        .filter(|file| {
            std::fs::read_to_string(file)
                .is_ok_and(|text| raw.iter().any(|call| text.contains(call)))
        })
        .map(|file| file.display().to_string())
        .collect();
    assert!(
        found.is_empty(),
        "these start a window move without counting it: {found:?}"
    );
}

fn settings(cx: &mut TestAppContext) -> (Arc<MockUiHost>, WindowHandle<SettingsWindowView>) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| crate::open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    cx.run_until_parked();
    (host, handle)
}

fn command(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>, id: &'static str) {
    handle.with_view(cx, |view, window, cx| {
        view.handle(Msg::Command(SharedString::new_static(id)), window, cx)
    });
    cx.run_until_parked();
}

fn drawn(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>) {
    handle.with_view(cx, |_, window, _| window.refresh());
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let _ = visual.debug_bounds("settings-pane:General");
}

fn back_to(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    saved: gpui::Pixels,
) -> gpui::Pixels {
    handle.with_view(cx, |view, _, cx| {
        view.scroll.set_offset(gpui::point(gpui::px(0.), saved));
        view.go_to(crate::settings::rows::Pane::Profiles, cx);
    });
    drawn(cx, handle);
    command(cx, handle, "settings:back");
    drawn(cx, handle);
    cx.in_window(handle.into(), |_, window, cx| {
        window.simulate_next_frame(cx)
    });
    cx.run_until_parked();
    handle.read_view(cx, |view, _| view.scroll.offset().y)
}

fn restores(sharing: &Sharing) -> (u64, u64) {
    let fields = sharing.taken();
    (
        Sharing::count_of(&fields, "settings_scroll_restores"),
        Sharing::count_of(&fields, "settings_scroll_restores_unreachable"),
    )
}

#[gpui::test]
fn a_saved_settings_scroll_past_the_page_end_opens_at_the_top_and_is_counted(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("settings-scroll-unreachable");
    let (_host, handle) = settings(cx);
    drawn(cx, handle);
    let reach = handle.read_view(cx, |view, _| view.scroll.max_offset().y);
    let landed = back_to(cx, handle, -(reach + gpui::px(5000.)));
    assert_eq!(landed, gpui::px(0.), "an unreachable spot opens at the top");
    assert_eq!(restores(&sharing), (0, 1));
    if reach > gpui::px(4.) {
        let partway = -(reach / 2.);
        let landed = back_to(cx, handle, partway);
        assert_eq!(landed, partway);
        assert_eq!(restores(&sharing), (1, 0));
    }
}
