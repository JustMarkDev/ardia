use super::support::{Browser, SteppedClock, float_the_sidebar, tab_selector, top_strip};
use ardia_state::model::{Orientation, TabPin};
use ardia_state::{Action, PageUpdate, TabId};
use gpui::{Modifiers, MouseButton, TestAppContext};

const HOME: &str = "https://music.example/";
const CURRENT: &str = "https://music.example/album/42?track=7#lyrics";

fn pin(browser: &Browser, cx: &mut TestAppContext) -> TabId {
    let tab = browser.new_tab(cx, HOME);
    browser.set_pin(cx, &tab, Some(TabPin::TILE));
    tab
}

fn away(browser: &Browser, cx: &mut TestAppContext) -> TabId {
    let tab = pin(browser, cx);
    browser.act(
        cx,
        Action::RenameTab {
            tab: tab.clone(),
            title: Some("Music".into()),
        },
    );
    browser.act(
        cx,
        Action::SetTabIcon {
            tab: tab.clone(),
            icon: Some("music.note".into()),
        },
    );
    browser.update_page(
        cx,
        &tab,
        PageUpdate {
            url: Some(CURRENT.into()),
            can_go_back: Some(true),
            audible: Some(true),
            ..PageUpdate::default()
        },
    );
    browser.settle_rows(cx);
    tab
}

fn pop(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, prefix: &str) -> TabId {
    let before = browser.state();
    assert_eq!(before.tabs[tab].url, CURRENT);
    let primary = if cx.read(crate::platform::current).is_mac() {
        Modifiers::command()
    } else {
        Modifiers::control()
    };
    let tile = tab_selector(prefix, tab);
    browser.click_with(cx, tile, primary);
    let state = browser.state();
    assert_eq!(state.tabs.len(), before.tabs.len() + 1);
    assert_eq!(&browser.active(), tab);
    let live = &state.tabs[tab];
    assert_eq!(live.url, CURRENT);
    assert_eq!(live.page, before.tabs[tab].page);
    assert_eq!(live.live, before.tabs[tab].live);
    assert_eq!(live.profile_id, before.tabs[tab].profile_id);
    assert_eq!(live.window_id, browser.window);
    assert!(!live.is_pinned());
    assert!(live.pinned_url.is_none());
    assert!(live.custom_title.is_none());
    assert!(live.custom_icon.is_none());
    assert!(state.split_of(tab.as_str()).is_none());
    let slot = before.windows[&browser.window]
        .tab_ids
        .iter()
        .position(|id| id == tab)
        .unwrap();
    let home = &state.tabs[&state.windows[&browser.window].tab_ids[slot]];
    assert!(!before.tabs.contains_key(&home.id));
    assert_eq!(home.url, HOME);
    assert_eq!(home.page.navigation(), Some(HOME));
    assert_eq!(home.pinned_url.as_deref(), Some(HOME));
    assert_eq!(home.pin, Some(TabPin::TILE));
    assert_eq!(home.custom_title.as_deref(), Some("Music"));
    assert_eq!(home.custom_icon.as_deref(), Some("music.note"));
    assert!(!home.live.audible);
    home.id.clone()
}

#[gpui::test]
fn active_tile_in_sidebar(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = away(&browser, cx);
    pop(&browser, cx, &tab, "tile");
}

#[gpui::test]
fn background_tile_in_top_strip(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = top_strip(cx);
    let tab = away(&browser, cx);
    browser.new_tab(cx, "https://other.example/");
    browser.settle_strip(cx);
    pop(&browser, cx, &tab, "strip-pin");
}

#[gpui::test]
fn floating_sidebar_preserves_the_split(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let other = pin(&browser, cx);
    let tab = away(&browser, cx);
    browser.split_tabs(
        cx,
        vec![tab.clone(), other.clone()],
        Orientation::Horizontal,
    );
    browser.settle_rows(cx);
    float_the_sidebar(&browser, cx);
    let home = pop(&browser, cx, &tab, "tile");
    let state = browser.state();
    assert_eq!(
        state.split_of(home.as_str()).unwrap().tab_ids(),
        [home, other]
    );
}

#[gpui::test]
fn at_home_and_unloaded_tiles_never_spawn_duplicates(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let home = pin(&browser, cx);
    let asleep = away(&browser, cx);
    browser.act(
        cx,
        Action::ToggleReopenAtPinnedUrl {
            tab: asleep.clone(),
        },
    );
    browser.act(
        cx,
        Action::UnloadTopApp {
            tab: asleep.clone(),
        },
    );
    browser.settle_rows(cx);
    let before = browser.state();
    assert_eq!(before.tabs[&asleep].url, CURRENT);
    assert!(!before.tabs[&asleep].page.has_page());
    for tab in [&home, &asleep] {
        browser.click_with(
            cx,
            tab_selector("tile", tab),
            crate::keybindings::primary_modifiers(),
        );
        let state = browser.state();
        assert_eq!(state.tabs.len(), before.tabs.len());
        assert_eq!(state.tabs[tab].url, before.tabs[tab].url);
        assert!(state.tabs[tab].is_pinned());
    }
}

#[gpui::test]
fn releasing_outside_a_tile_does_not_pop_it_out(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = away(&browser, cx);
    let tile = browser.drawn(cx, tab_selector("tile", &tab));
    let primary = crate::keybindings::primary_modifiers();
    let before = browser.state();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(tile.center(), MouseButton::Left, primary);
    visual.simulate_mouse_up(
        gpui::point(gpui::px(500.), gpui::px(350.)),
        MouseButton::Left,
        primary,
    );
    visual.run_until_parked();
    assert_eq!(browser.state().tabs.len(), before.tabs.len());
    assert_eq!(browser.state().tabs[&tab].url, CURRENT);
}

#[gpui::test]
fn a_pinned_row_in_the_dock_still_toggles_selection(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = top_strip(cx);
    let tab = away(&browser, cx);
    browser.set_pin(cx, &tab, Some(TabPin::Row));
    let other = browser.new_tab(cx, "https://other.example/");
    browser.settle_strip(cx);
    browser.click_with(
        cx,
        tab_selector("strip-pin", &tab),
        crate::keybindings::primary_modifiers(),
    );
    let state = browser.state();
    assert_eq!(browser.active(), other);
    assert!(
        state.windows[&browser.window]
            .chrome
            .selection
            .contains(&tab)
    );
    assert_eq!(state.tabs[&tab].url, CURRENT);
}

#[gpui::test]
fn a_gmail_tile_pops_out_an_open_email_or_another_folder(cx: &mut TestAppContext) {
    let inbox = "https://mail.google.com/mail/u/0/#inbox";
    for elsewhere in [
        "https://mail.google.com/mail/u/0/#inbox/FMfcgzQZTabcdef",
        "https://mail.google.com/mail/u/0/#sent",
    ] {
        let browser = Browser::open(cx);
        let tab = browser.new_tab(cx, inbox);
        browser.set_pin(cx, &tab, Some(TabPin::TILE));
        browser.update_page(
            cx,
            &tab,
            PageUpdate {
                url: Some(elsewhere.into()),
                can_go_back: Some(true),
                ..PageUpdate::default()
            },
        );
        browser.settle_rows(cx);
        let before = browser.state();
        browser.click_with(
            cx,
            tab_selector("tile", &tab),
            crate::keybindings::primary_modifiers(),
        );
        let state = browser.state();
        assert_eq!(state.tabs.len(), before.tabs.len() + 1, "{elsewhere}");
        assert_eq!(state.tabs[&tab].url, elsewhere);
        assert!(!state.tabs[&tab].is_pinned(), "{elsewhere}");
        assert!(
            state
                .tabs
                .values()
                .any(|t| t.pin == Some(TabPin::TILE) && t.url == inbox),
            "{elsewhere}"
        );
    }
}
