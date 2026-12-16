use ardia_state::windows::Popover;
use gpui::{TestAppContext, point, px};

use super::support::{Browser, popover, send_and_park as send};
use super::usage_sharing::sharing_on;
use crate::msg::Msg;

fn press_far_corner(browser: &Browser, cx: &mut TestAppContext) {
    browser.redraw(cx);
    let size = browser.update(cx, |_, window, _| window.viewport_size());
    let mut visual = browser.visual(cx);
    visual.simulate_click(
        point(size.width - px(12.), size.height - px(12.)),
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
}

#[gpui::test]
fn a_press_outside_site_controls_closes_it_and_is_counted(cx: &mut TestAppContext) {
    let sharing = sharing_on("popover-press-closes");
    let browser = Browser::open(cx);
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    assert_eq!(popover(&browser), Some(Popover::SiteControls));
    let _ = sharing.taken();
    press_far_corner(&browser, cx);
    assert_eq!(popover(&browser), None);
    assert_eq!(sharing.take_one("popover_press_closes"), 1);

    send(&browser, cx, Msg::TogglePopover(Popover::Downloads));
    assert_eq!(popover(&browser), Some(Popover::Downloads));
    let _ = sharing.taken();
    press_far_corner(&browser, cx);
    assert_eq!(popover(&browser), None);
    assert_eq!(sharing.take_one("popover_press_closes"), 0);
}

fn command_bar_open(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser
        .handle
        .read_with(cx, |view, _| view.panel().is_open())
        .expect("the window is open")
}

#[gpui::test]
fn a_press_outside_the_command_bar_closes_it_and_is_counted(cx: &mut TestAppContext) {
    let sharing = sharing_on("command-bar-outside-press");
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-l");
    assert!(command_bar_open(&browser, cx));
    let _ = sharing.taken();
    press_far_corner(&browser, cx);
    assert!(!command_bar_open(&browser, cx));
    assert_eq!(sharing.take_one("command_bar_outside_press_closes"), 1);

    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    browser.keys(cx, "cmd-l");
    assert!(command_bar_open(&browser, cx));
    assert_eq!(popover(&browser), Some(Popover::SiteControls));
    let _ = sharing.taken();
    press_far_corner(&browser, cx);
    assert!(!command_bar_open(&browser, cx));
    assert_eq!(
        sharing.take_one("command_bar_outside_press_closes"),
        1,
        "a press that closes the bar over an occluding popover counts"
    );

    press_far_corner(&browser, cx);
    assert_eq!(popover(&browser), None);
    assert_eq!(
        sharing.take_one("command_bar_outside_press_closes"),
        0,
        "a press that closes only the popover doesn't"
    );
}

#[gpui::test]
fn show_history_asks_the_history_page_to_focus_its_search_once(cx: &mut TestAppContext) {
    let sharing = sharing_on("history-search-focus");
    let browser = Browser::open(cx);
    let _ = sharing.taken();
    send(&browser, cx, Msg::command("showHistory"));
    browser.redraw(cx);
    let fields = sharing.taken();
    let count = |name| super::usage_sharing::Sharing::count_of(&fields, name);
    assert_eq!(count("history_search_focus_requests"), 1);
    assert_eq!(count("history_search_focused"), 1);
    browser.redraw(cx);
    assert_eq!(sharing.take_one("history_search_focused"), 0);
}

#[gpui::test]
fn a_loading_page_keeps_the_stop_breathing_clock_running(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://slow.test/");
    browser.act(
        cx,
        ardia_state::Action::UpdatePage {
            tab,
            update: ardia_state::actions::PageUpdate {
                loading: Some(true),
                ..Default::default()
            },
        },
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "toolbar-reload").is_some());
    crate::content::stop_breathing::drop_stop_breathing();
    std::thread::sleep(std::time::Duration::from_millis(1_200));
    browser.redraw(cx);
    assert!(crate::content::stop_breathing::take_stop_breathing_s() >= 1);
}

fn middle_click_reload(browser: &Browser, cx: &mut TestAppContext, modifiers: gpui::Modifiers) {
    cx.executor().advance_clock(super::support::CLICK_REACH);
    browser.redraw(cx);
    let at = browser.drawn(cx, "toolbar-reload").center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(at, gpui::MouseButton::Middle, modifiers);
    visual.simulate_mouse_up(at, gpui::MouseButton::Middle, modifiers);
    visual.run_until_parked();
}

#[gpui::test]
fn a_middle_click_on_reload_duplicates_the_tab_behind_it_and_shift_brings_the_copy_forward(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("reload-middle-click");
    let browser = Browser::open(cx);
    browser.act(
        cx,
        ardia_state::Action::NewTab {
            window: browser.window.clone(),
            tab: ardia_state::NewTab::default(),
        },
    );
    let blank = browser.tab_count();
    middle_click_reload(&browser, cx, gpui::Modifiers::none());
    assert_eq!(
        browser.tab_count(),
        blank,
        "a tab with no address has nothing to copy"
    );
    assert_eq!(sharing.take_one("reload_middle_click_duplicates"), 0);

    let source = browser.new_tab(cx, "https://a.test/");
    let before = browser.tab_count();
    middle_click_reload(&browser, cx, gpui::Modifiers::none());
    assert_eq!(browser.tab_count(), before + 1);
    let state = browser.state();
    let order = &state.windows[&browser.window].tab_ids;
    let at = order.iter().position(|t| t == &source).expect("the source");
    let copy = order
        .get(at + 1)
        .cloned()
        .expect("a copy beside its source");
    assert_eq!(state.tabs[&copy].url, "https://a.test/");
    assert_eq!(browser.active(), source, "the copy opens behind");
    assert_eq!(sharing.take_one("reload_middle_click_duplicates"), 1);

    middle_click_reload(&browser, cx, gpui::Modifiers::shift());
    assert_eq!(browser.tab_count(), before + 2);
    let front = browser.active();
    assert!(
        front != source && front != copy,
        "shift brings the new copy forward"
    );
    let state = browser.state();
    let order = &state.windows[&browser.window].tab_ids;
    let at = order.iter().position(|t| t == &source).expect("the source");
    assert_eq!(order.get(at + 1), Some(&front));
    assert_eq!(state.tabs[&front].url, "https://a.test/");
}

#[cfg(target_os = "macos")]
fn open_switcher(browser: &Browser, cx: &mut TestAppContext, tabs: usize) {
    browser.act(
        cx,
        ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("tabSwitcherOrder", "inOrder"),
            from_sync: false,
        },
    );
    for i in 0..tabs {
        browser.new_tab(cx, &format!("https://site{i}.example/"));
    }
    browser.keys(cx, "ctrl-tab");
    std::thread::sleep(
        crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
    );
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_some(),
        "the switcher shows"
    );
}

#[cfg(target_os = "macos")]
fn press_first_card(browser: &Browser, cx: &mut TestAppContext) {
    let open = crate::sidebar::tab_switcher::peek(browser.window.as_str()).expect("switcher open");
    let first_id = open.ids[0].clone();
    let selector: &'static str = Box::leak(format!("switcher-card:{first_id}").into_boxed_str());
    let card = browser.drawn(cx, selector);
    let mut visual = browser.visual(cx);
    visual.simulate_click(card.center(), gpui::Modifiers::none());
    visual.run_until_parked();
}

#[gpui::test]
#[cfg(target_os = "macos")]
fn an_overflowing_switcher_counts_its_open_once_and_each_pick(cx: &mut TestAppContext) {
    let sharing = sharing_on("switcher-overflow");
    let browser = Browser::open(cx);
    open_switcher(&browser, cx, 14);
    browser.redraw(cx);
    let opened = sharing.taken();
    assert_eq!(
        super::usage_sharing::Sharing::count_of(&opened, "tab_switcher_overflow_opens"),
        1
    );
    press_first_card(&browser, cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_none(),
        "the pick closes it"
    );
    assert_eq!(sharing.take_one("tab_switcher_overflow_clicks"), 1);
}

#[gpui::test]
#[cfg(target_os = "macos")]
fn a_switcher_that_fits_counts_no_overflow(cx: &mut TestAppContext) {
    let sharing = sharing_on("switcher-fits");
    let browser = Browser::open(cx);
    open_switcher(&browser, cx, 2);
    let opened = sharing.taken();
    assert_eq!(
        super::usage_sharing::Sharing::count_of(&opened, "tab_switcher_overflow_opens"),
        0
    );
    press_first_card(&browser, cx);
    assert_eq!(sharing.take_one("tab_switcher_overflow_clicks"), 0);
}
