use std::time::{Duration, Instant};

use ardia_state::Action;
use gpui::{Modifiers, TestAppContext};

use super::support::Browser;
use super::usage_sharing::sharing_on;
use crate::host::UiHost;
use crate::host_data::ExtensionItem;
use crate::sidebar::{row_look, scroll_hold};

fn setting(browser: &Browser, cx: &mut TestAppContext, key: &str, value: &str) {
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set(key, value),
    );
}

fn point_at(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    let at = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

#[gpui::test]
fn a_row_entered_while_the_list_scrolls_takes_the_hover_once_it_is_still(cx: &mut TestAppContext) {
    let sharing = sharing_on("scroll-held-hover");
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://held.example/");
    browser.new_tab(cx, "https://other.example/");
    browser.redraw(cx);
    let row: &'static str = Box::leak(format!("tab-row:{tab}").into_boxed_str());
    let window = browser.window.as_str().to_owned();
    scroll_hold::note_scrolled(&window, Instant::now());
    let _ = sharing.taken();
    point_at(&browser, cx, row);
    assert!(
        !row_look::is_hovered(&window, tab.as_str()),
        "no hover while the list moves"
    );
    assert_eq!(sharing.take_one("sidebar_scroll_held_hovers"), 1);
    let settle = scroll_hold::ROWS_SETTLE + Duration::from_millis(30);
    std::thread::sleep(settle);
    cx.executor().advance_clock(settle);
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(
        row_look::is_hovered(&window, tab.as_str()),
        "the held row takes the hover once still"
    );
    assert_eq!(sharing.take_one("sidebar_scroll_held_hovers"), 0);
    let card = Duration::from_millis(ardia_theme::motion::HOVER_CARD_DELAY_MS + 50);
    cx.executor().advance_clock(card);
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-hover-card").is_some(),
        "resting on the row after the hold opens its card"
    );
}

#[gpui::test]
fn a_still_list_hovers_at_once(cx: &mut TestAppContext) {
    let sharing = sharing_on("scroll-still-hover");
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://still.example/");
    browser.new_tab(cx, "https://other.example/");
    browser.redraw(cx);
    let row: &'static str = Box::leak(format!("tab-row:{tab}").into_boxed_str());
    let _ = sharing.taken();
    point_at(&browser, cx, row);
    assert!(row_look::is_hovered(browser.window.as_str(), tab.as_str()));
    assert_eq!(sharing.take_one("sidebar_scroll_held_hovers"), 0);
}

#[gpui::test]
fn sidebar_row_actions_follow_the_live_row_height(cx: &mut TestAppContext) {
    for (minimal, size) in [(true, "default"), (false, "larger"), (false, "default")] {
        let browser = Browser::open_with(cx, |host| {
            host.dispatch(Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new()
                    .set("minimalismMode", minimal)
                    .set("sidebarTextSize", size)
                    .set("showTabMenuButton", true),
                from_sync: false,
            });
        });
        let row = super::support::id_selector("tab-row", browser.active().as_str());
        browser.settle_rows(cx);
        point_at(&browser, cx, row);
        for (container, action) in [(row, "row-close"), ("new-tab-row", "new-tab-overflow")] {
            let outer = browser.drawn(cx, container);
            let button = browser.drawn(cx, action);
            let inset = (outer.size.height - button.size.height) / 2.;
            assert_eq!(
                outer.right() - button.right(),
                inset,
                "{action} {minimal} {size}"
            );
        }
    }
}

fn pinned(id: &str) -> ExtensionItem {
    ExtensionItem {
        id: id.into(),
        name: id.into(),
        enabled: true,
        pinned: true,
        pinned_index: Some(0),
        has_action: true,
        ..ExtensionItem::default()
    }
}

#[gpui::test]
fn narrow_sidebar_keeps_pinned_extensions_reachable(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| host.set_extensions(vec![pinned("fixture")]));
    let tab = browser.new_tab(cx, "https://github.com/ardia-browser/ardia");
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new()
            .set("addressBar", "sidebar")
            .set("sidebarWidth", ardia_theme::layout::SIDEBAR_MIN_WIDTH),
    );
    browser.redraw(cx);
    point_at(&browser, cx, "arc-address-actions");
    let button = browser.drawn(cx, "toolbar-action:fixture");
    let field = browser.drawn(cx, "arc-address");
    let url = browser.drawn(cx, "arc-address-text");
    assert!(button.right() <= field.right() && button.left() >= url.right());
    assert!(url.size.width >= gpui::px(50.0));
    browser.click(cx, "toolbar-action:fixture");
    assert!(
        browser
            .host
            .calls()
            .contains(&crate::mock::HostCall::Extension {
                tab,
                extension: "fixture".into(),
            })
    );

    setting(&browser, cx, "addressBarButtons", "always");
    browser
        .host
        .set_extensions(vec![pinned("fixture"), pinned("second"), pinned("third")]);
    browser.redraw(cx);
    browser.click(cx, "toolbar-extensions");
    assert!(browser.bounds(cx, "menu-extension:fixture").is_some());
    assert!(browser.bounds(cx, "menu-extension:second").is_some());
    assert!(browser.bounds(cx, "menu-extension:third").is_some());
}

#[gpui::test]
fn sidebar_pins_fit_beside_the_address_at_regular_widths(cx: &mut TestAppContext) {
    use super::support::setting;
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://github.com/ardia-browser/ardia");
    setting(&browser, cx, "addressBar", "sidebar");
    for mode in ["always", "hover"] {
        setting(&browser, cx, "addressBarButtons", mode);
        for width in [188, 200, 250] {
            setting(&browser, cx, "sidebarWidth", width);
            for count in 1..=3 {
                browser.host.set_extensions(
                    ["a", "b", "c"]
                        .into_iter()
                        .take(count)
                        .map(pinned)
                        .collect(),
                );
                browser.redraw(cx);
                if mode == "hover" {
                    point_at(&browser, cx, "arc-address-text");
                    assert!(browser.bounds(cx, "sidebar-field-extensions").is_none());
                    point_at(&browser, cx, "arc-address-actions");
                }
                let field = browser.drawn(cx, "arc-address");
                let url = browser.drawn(cx, "arc-address-text");
                assert!(url.size.width >= gpui::px(26.0));
                assert!(
                    browser.bounds(cx, "toolbar-extensions").is_none(),
                    "{mode} {width} {count}"
                );
                let mut end = url.right();
                for id in ["toolbar-action:a", "toolbar-action:b", "toolbar-action:c"]
                    .into_iter()
                    .take(count)
                {
                    let pin = browser.drawn(cx, id);
                    assert!(pin.left() >= end && pin.right() <= field.right());
                    end = pin.right();
                }
            }
        }
    }
}

fn reader_and_zoom(browser: &Browser, cx: &mut TestAppContext) {
    let tab = browser.active();
    browser.host.set_reader(
        tab.clone(),
        crate::pages::reader::ReaderStatus {
            available: true,
            active: false,
        },
    );
    browser.act(cx, Action::SetZoom { tab, zoom: 1.25 });
}

#[gpui::test]
fn narrow_toolbar_keeps_page_controls_inside_the_field_beside_a_pin(cx: &mut TestAppContext) {
    use super::support::setting;
    let _linux =
        super::corner_plate_overlays::Drawn::on(ardia_state::shortcuts::Platform::Linux, None);
    let browser = pinned_toolbar(cx, ardia_theme::layout::MIN_WINDOW_WIDTH);
    setting(&browser, cx, "windowButtons", "hidden");
    reader_and_zoom(&browser, cx);
    let tab = browser.active();
    for (extra, last) in [
        (3.0, "url-zoom"),
        (0.0, "url-zoom"),
        (25.0, "url-popups"),
        (54.0, "url-popups"),
    ] {
        if last == "url-popups" {
            super::split_pane_handle::block_popup(&browser, &tab);
        }
        browser.visual(cx).simulate_resize(gpui::size(
            gpui::px(ardia_theme::layout::MIN_WINDOW_WIDTH + extra),
            gpui::px(600.0),
        ));
        browser.redraw(cx);
        let field = browser.drawn(cx, "url-field");
        let pin = browser.drawn(cx, "toolbar-action:fixture");
        let site = browser.drawn(cx, "url-site-controls");
        let trailing = browser.drawn(cx, last);
        let first = browser
            .bounds(cx, "url-copy")
            .or_else(|| browser.bounds(cx, "url-bookmark"))
            .or_else(|| browser.bounds(cx, "url-split"))
            .unwrap_or(site);
        assert!(
            first.left() >= field.left() + gpui::px(32.0),
            "{field:?} {first:?}"
        );
        assert!(trailing.right() <= field.right() && field.right() <= pin.left());
    }
}

#[gpui::test]
fn toolbar_field_action_insets_follow_the_button_size(cx: &mut TestAppContext) {
    let browser = pinned_toolbar(cx, 1100.);
    for compact in [true, false] {
        browser.patch(
            cx,
            ardia_state::settings::SettingsPatch::new().set("compactToolbar", compact),
        );
        browser.redraw(cx);
        let field = browser.drawn(cx, "url-field");
        let button = browser.drawn(cx, "url-site-controls");
        assert_eq!(field.right() - button.right(), button.top() - field.top());
    }
}

fn pinned_toolbar(cx: &mut TestAppContext, width: f32) -> Browser {
    let browser = Browser::open_with(cx, |host| host.set_extensions(vec![pinned("fixture")]));
    super::support::apply_settings_and_redraw(
        &browser,
        cx,
        ardia_state::settings::SettingsPatch::new()
            .set("addressBar", "toolbar")
            .set("addressBarButtons", "always")
            .set("windowButtons", "native")
            .set("pageFrame", ardia_theme::layout::PAGE_FRAME_MAX),
    );
    cx.simulate_window_resize(
        browser.handle.into(),
        gpui::size(gpui::px(width), gpui::px(600.0)),
    );
    browser.redraw(cx);
    browser
}

fn toolbar_room(browser: &Browser, cx: &mut TestAppContext) -> gpui::Pixels {
    let bar = browser.drawn(cx, "toolbar");
    let corner = browser.drawn(cx, "caption-corner");
    corner.left() - gpui::px(crate::window::caption_buttons::CORNER_GAP) - bar.left()
}

#[gpui::test]
fn narrow_toolbar_keeps_pins_clear_of_native_window_buttons(cx: &mut TestAppContext) {
    use super::corner_plate_overlays::{Drawn, desktops};
    use ardia_state::shortcuts::Platform;
    for (case, platform, buttons) in desktops()
        .into_iter()
        .chain([("macOS", Platform::Mac, None)])
    {
        let _drawn = Drawn::on(platform, buttons);
        let browser = pinned_toolbar(cx, ardia_theme::layout::MIN_WINDOW_WIDTH);
        let pin = browser.drawn(cx, "toolbar-action:fixture");
        let field = browser.drawn(cx, "url-field");
        let toggle = browser.drawn(cx, "toolbar-sidebar");
        assert!(
            toggle.right() <= field.left() && field.right() <= pin.left(),
            "{case}"
        );
        if let Some(corner) = browser.bounds(cx, "caption-corner") {
            assert!(pin.right() <= corner.left(), "{case}");
        }
    }
}

#[gpui::test]
fn narrow_toolbar_keeps_blocked_popups_reachable_beside_a_pin(cx: &mut TestAppContext) {
    use super::corner_plate_overlays::{Drawn, desktops};
    use crate::mock::HostCall;
    use crate::site::model::{PopupsAnswer, SiteAnswer};
    let (_, platform, buttons) = desktops()[1];
    let _drawn = Drawn::on(platform, buttons);
    for (window, room) in [(596.0, 250.0), (500.0, 154.0)] {
        let browser = pinned_toolbar(cx, window);
        let tab = browser.active();
        super::split_pane_handle::block_popup(&browser, &tab);
        if room == 154.0 {
            reader_and_zoom(&browser, cx);
        }
        browser.redraw(cx);
        assert_eq!(toolbar_room(&browser, cx), gpui::px(room));
        assert!(browser.bounds(cx, "toolbar-action:fixture").is_some());
        assert!(browser.bounds(cx, "toolbar-sidebar").is_some());
        if room == 250.0 {
            browser.click(cx, "url-popups");
        } else {
            browser.click(cx, "toolbar-navigation");
            for item in [
                "menu-siteControls",
                "menu-zoom",
                "menu-toggleReader",
                "menu-openSplitPane",
            ] {
                assert!(browser.bounds(cx, item).is_some(), "{item}");
            }
            browser.click(cx, "menu-popups");
        }
        browser.click(cx, "popups-once");
        assert!(browser.host.calls().contains(&HostCall::SiteAnswer(
            tab,
            SiteAnswer::Popups(PopupsAnswer::OnlyOnce)
        )));
    }
}

#[gpui::test]
fn folded_navigation_moves_with_prepended_controls(cx: &mut TestAppContext) {
    use super::corner_plate_overlays::{Drawn, desktops};
    use crate::chrome_slots::{self, Composition, Contribution, SlotId};
    use gpui::prelude::*;
    let (_, platform, buttons) = desktops()[2];
    let _drawn = Drawn::on(platform, buttons);
    let browser = pinned_toolbar(cx, 500.);
    let mut actions = Vec::new();
    for (count, compact) in [(1, false), (1, true), (4, false), (4, true)] {
        while actions.len() < count {
            let index = actions.len();
            actions.push(cx.update(|cx| {
                chrome_slots::register(
                    Contribution::new(
                        "leading",
                        SlotId::ToolbarLeading,
                        Composition::Prepend,
                        move |_, _| {
                            gpui::div()
                                .size(gpui::px(28.))
                                .flex_none()
                                .debug_selector(move || format!("before-navigation-{index}"))
                                .into_any_element()
                        },
                    ),
                    cx,
                )
            }));
        }
        super::support::apply_settings_and_redraw(
            &browser,
            cx,
            ardia_state::settings::SettingsPatch::new().set("compactToolbar", compact),
        );
        let button = browser.bounds(cx, "before-navigation-0").unwrap();
        let viewport = browser.bounds(cx, "toolbar-prepend").unwrap();
        let nav = browser.bounds(cx, "toolbar-navigation").unwrap();
        assert!((nav.center().y - button.center().y).abs() <= gpui::px(1.));
        let field = browser.bounds(cx, "url-field").unwrap();
        assert!(viewport.size.width >= button.size.width);
        if count == 1 {
            assert_eq!(button, viewport);
        } else if !compact {
            let at = viewport.center();
            let mut visual = browser.visual(cx);
            visual.simulate_mouse_move(at, None, Modifiers::none());
            visual.simulate_event(super::support::swipe_event(
                at,
                -36.,
                gpui::ScrollPhase::Changed,
            ));
            visual.run_until_parked();
            browser.redraw(cx);
            assert!(browser.bounds(cx, "before-navigation-0").unwrap().left() < button.left());
            assert_eq!(browser.bounds(cx, "toolbar-navigation"), Some(nav));
        }
        assert!(
            viewport.right() <= nav.left() && nav.right() <= field.left(),
            "{button:?} {nav:?} {field:?}"
        );
        let tab = browser.active();
        browser.update_page(
            cx,
            &tab,
            ardia_state::PageUpdate {
                loading: Some(false),
                ..Default::default()
            },
        );
        browser.host.take_calls();
        browser.click(cx, "toolbar-navigation");
        browser.redraw(cx);
        browser.click(cx, "menu-reload");
        assert!(
            browser
                .host
                .calls()
                .contains(&crate::mock::HostCall::Reload { tab, hard: false })
        );
    }
}

#[gpui::test]
fn folded_toolbar_keeps_navigation_reachable_beside_a_pin(cx: &mut TestAppContext) {
    use super::corner_plate_overlays::{Drawn, desktops};
    use crate::mock::HostCall;
    let (_, platform, buttons) = desktops()[2];
    let _drawn = Drawn::on(platform, buttons);
    let browser = pinned_toolbar(cx, 500.0);
    let tab = browser.active();
    browser.update_page(
        cx,
        &tab,
        ardia_state::PageUpdate {
            can_go_back: Some(true),
            can_go_forward: Some(true),
            loading: Some(false),
            ..Default::default()
        },
    );
    browser.redraw(cx);
    assert_eq!(toolbar_room(&browser, cx), gpui::px(187.0));
    assert!(browser.bounds(cx, "toolbar-action:fixture").is_some());
    for (item, call) in [
        ("menu-back", HostCall::Back(tab.clone())),
        ("menu-forward", HostCall::Forward(tab.clone())),
        ("menu-reload", HostCall::Reload { tab, hard: false }),
    ] {
        browser.click(cx, "toolbar-navigation");
        browser.click(cx, item);
        assert!(browser.host.calls().contains(&call), "{item}");
    }
}

#[gpui::test]
fn a_pin_follows_the_address_bar_and_remains_in_site_controls_in_minimalism(
    cx: &mut TestAppContext,
) {
    use super::support::setting;
    use crate::msg::Msg;
    let browser = Browser::open_with(cx, |host| host.set_extensions(vec![pinned("fixture")]));
    let tab = browser.new_tab(cx, "https://example.com/");
    browser
        .host
        .set_site_panel(tab, crate::site::SitePanel::default());
    setting(&browser, cx, "addressBarButtons", "always");
    setting(&browser, cx, "sidebarWidth", 182);
    for layout in ["top", "sidebar"] {
        setting(&browser, cx, "tabLayout", layout);
        setting(&browser, cx, "addressBar", "toolbar");
        assert!(browser.bounds(cx, "toolbar-action:fixture").is_some());
    }
    setting(&browser, cx, "addressBar", "sidebar");
    assert!(browser.bounds(cx, "toolbar-action:fixture").is_some());
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, window, cx| {
        view.snap_dock(0.0);
        view.handle(Msg::EdgeHover(true), window, cx);
        view.peek.snap(1.0);
    });
    browser.redraw(cx);
    assert!(browser.bounds(cx, "peek-sidebar").is_some());
    assert!(browser.bounds(cx, "toolbar-action:fixture").is_some());
    setting(&browser, cx, "minimalismMode", true);
    assert!(browser.bounds(cx, "arc-address").is_none());
    super::support::send_and_park(
        &browser,
        cx,
        Msg::TogglePopover(ardia_state::windows::Popover::SiteControls),
    );
    assert!(browser.bounds(cx, "site-extension:fixture").is_some());
}

#[gpui::test]
fn the_empty_tabs_sidebar_field_shows_pinned_extensions_and_counts_presses(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("empty-field-extensions");
    let browser = Browser::open_with(cx, |host| host.set_extensions(vec![pinned("fixture")]));
    setting(&browser, cx, "addressBar", "sidebar");
    browser.new_tab(cx, "");
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "sidebar-field-extensions").is_none(),
        "hover mode hides them until the trailing edge is pointed at"
    );
    point_at(&browser, cx, "arc-address");
    assert!(
        browser.bounds(cx, "sidebar-field-extensions").is_none(),
        "pointing at the placeholder text keeps extensions tucked away"
    );
    assert!(browser.bounds(cx, "field-actions-hint").is_some());
    point_at(&browser, cx, "arc-address-actions");
    assert!(browser.bounds(cx, "sidebar-field-extensions").is_some());
    let _ = sharing.taken();
    browser.click(cx, "sidebar-field-extensions");
    assert_eq!(sharing.take_one("empty_tab_sidebar_extension_presses"), 1);
}

#[gpui::test]
fn the_empty_tabs_sidebar_field_reaches_extensions_and_bookmarks_without_a_menu_bar(
    cx: &mut TestAppContext,
) {
    let extras =
        crate::sidebar::empty_field_buttons(ardia_state::shortcuts::Platform::current(), true);
    if !extras.extensions {
        return;
    }
    let sharing = sharing_on("empty-field-menus");
    let unpinned = ExtensionItem {
        pinned: false,
        pinned_index: None,
        ..pinned("fixture")
    };
    let browser = Browser::open_with(cx, |host| host.set_extensions(vec![unpinned]));
    setting(&browser, cx, "addressBar", "sidebar");
    let tab = browser.new_tab(cx, "");
    browser.redraw(cx);
    for button in ["toolbar-extensions", "field-bookmarks"] {
        assert!(
            browser.bounds(cx, button).is_none(),
            "{button} waits for hover"
        );
    }
    point_at(&browser, cx, "arc-address");
    assert!(browser.bounds(cx, "field-actions-hint").is_some());
    point_at(&browser, cx, "arc-address-actions");
    for button in ["toolbar-extensions", "field-bookmarks"] {
        assert!(browser.bounds(cx, button).is_some(), "{button} on hover");
    }
    let _ = sharing.taken();
    browser.click(cx, "toolbar-extensions");
    assert_eq!(sharing.take_one("empty_tab_sidebar_extension_presses"), 1);
    for row in ["menu-manage", "menu-add", "menu-extension:fixture"] {
        assert!(browser.bounds(cx, row).is_some(), "{row} is listed");
    }
    browser.click(cx, "menu-extension:fixture");
    assert!(
        browser
            .host
            .calls()
            .contains(&crate::mock::HostCall::Extension {
                tab,
                extension: "fixture".into(),
            })
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "menu-manage").is_none());
    point_at(&browser, cx, "arc-address-actions");
    browser.click(cx, "field-bookmarks");
    assert_eq!(sharing.take_one("empty_tab_sidebar_bookmarks_opens"), 1);
    let shown = browser
        .state()
        .active_tab(browser.window.as_str())
        .and_then(|tab| crate::pages::InternalPage::of(&tab.url))
        .map(|page| page.kind());
    assert_eq!(shown, Some(crate::pages::PageKind::Bookmarks));
}

#[gpui::test]
fn the_new_tab_menus_never_push_a_pinned_extension_off_the_empty_field(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| host.set_extensions(vec![pinned("fixture")]));
    setting(&browser, cx, "addressBar", "sidebar");
    setting(&browser, cx, "addressBarButtons", "always");
    for width in [
        ardia_theme::layout::SIDEBAR_MIN_WIDTH,
        ardia_theme::layout::DEFAULT_SIDEBAR_WIDTH,
        ardia_theme::layout::SIDEBAR_MAX_WIDTH,
    ] {
        browser.patch(
            cx,
            ardia_state::settings::SettingsPatch::new().set("sidebarWidth", width),
        );
        browser.new_tab(cx, "");
        browser.redraw(cx);
        assert!(
            browser.bounds(cx, "toolbar-action:fixture").is_some(),
            "the pinned extension stays at {width} pt"
        );
    }
}

#[gpui::test]
fn always_shown_buttons_keep_the_new_tab_menus_in_view_and_pages_keep_their_own(
    cx: &mut TestAppContext,
) {
    let extras =
        crate::sidebar::empty_field_buttons(ardia_state::shortcuts::Platform::current(), true);
    let browser = Browser::open(cx);
    setting(&browser, cx, "addressBar", "sidebar");
    setting(&browser, cx, "addressBarButtons", "always");
    setting(&browser, cx, "addressBarAction", "bookmark");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "field-bookmark").is_some());
    assert!(browser.bounds(cx, "field-bookmarks").is_none());
    assert!(browser.bounds(cx, "toolbar-extensions").is_none());
    for url in ["", ardia_state::tabs::NEW_TAB_ADDRESS, "chrome://newtab/"] {
        browser.new_tab(cx, url);
        browser.redraw(cx);
        assert!(browser.bounds(cx, "field-bookmark").is_none(), "{url:?}");
        assert!(browser.bounds(cx, "arc-address-text").is_none(), "{url:?}");
        assert_eq!(
            browser.bounds(cx, "field-bookmarks").is_some(),
            extras.bookmarks,
            "{url:?}"
        );
        assert_eq!(
            browser.bounds(cx, "toolbar-extensions").is_some(),
            extras.extensions,
            "{url:?}"
        );
    }
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("showBookmarks", false),
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "field-bookmarks").is_none());
    assert_eq!(
        browser.bounds(cx, "toolbar-extensions").is_some(),
        extras.extensions
    );
}

#[gpui::test]
fn a_pages_sidebar_field_shows_them_too_without_counting_empty_tab_presses(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("page-field-extensions");
    let browser = Browser::open_with(cx, |host| host.set_extensions(vec![pinned("fixture")]));
    setting(&browser, cx, "addressBar", "sidebar");
    setting(&browser, cx, "addressBarButtons", "always");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "sidebar-field-extensions").is_some());
    let _ = sharing.taken();
    browser.click(cx, "sidebar-field-extensions");
    assert_eq!(sharing.take_one("empty_tab_sidebar_extension_presses"), 0);
}

#[gpui::test]
fn sidebar_site_controls_share_the_click_policy_in_both_positions(cx: &mut TestAppContext) {
    for (mode, selector) in [("always", "field-site"), ("hover", "field-site-trailing")] {
        let browser = Browser::open(cx);
        setting(&browser, cx, "addressBar", "sidebar");
        setting(&browser, cx, "addressBarButtons", mode);
        browser.new_tab(cx, "https://example.com/");
        browser.redraw(cx);
        if mode == "hover" {
            point_at(&browser, cx, "arc-address-actions");
        }
        let pressed = std::rc::Rc::new(std::cell::Cell::new(None));
        let _watch = browser.visual(cx).update(|window, _| {
            let pressed = pressed.clone();
            window.on_control_click(move |event, _, _| {
                if let gpui::ControlClick::Pressed(tag) = event {
                    pressed.set(Some(tag));
                }
            })
        });
        browser.click(cx, selector);
        assert_eq!(
            pressed.get(),
            Some(crate::press_telemetry::dead_click::SITE_CONTROLS),
            "{selector}"
        );
    }
}

#[gpui::test]
fn sidebar_address_field_keeps_url_clickable_on_left_and_reveals_capped_actions_on_right(
    cx: &mut TestAppContext,
) {
    let extensions: Vec<ExtensionItem> = ["a", "b", "c", "d"]
        .into_iter()
        .enumerate()
        .map(|(index, id)| ExtensionItem {
            id: id.into(),
            name: id.into(),
            enabled: true,
            pinned: true,
            pinned_index: Some(index as u32),
            has_action: true,
            ..ExtensionItem::default()
        })
        .collect();
    let browser = Browser::open_with(cx, |host| host.set_extensions(extensions));
    setting(&browser, cx, "addressBar", "sidebar");
    setting(&browser, cx, "addressBarButtons", "hover");
    browser.new_tab(cx, "https://github.com/ardia-browser/ardia");
    browser.redraw(cx);

    let field = browser.drawn(cx, "arc-address");
    let url_left = gpui::point(field.origin.x + gpui::px(24.0), field.center().y);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(url_left, None, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);

    assert!(
        browser.bounds(cx, "field-actions-hint").is_some(),
        "hovering the URL side shows the quiet trailing hint"
    );
    assert!(
        browser.bounds(cx, "field-site-trailing").is_none(),
        "hovering the URL side must not spawn action buttons under the pointer"
    );
    assert!(
        browser.bounds(cx, "sidebar-field-extensions").is_none(),
        "hovering the URL side must not spawn extension buttons under the pointer"
    );

    visual.simulate_click(url_left, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser
            .state()
            .window(browser.window.as_str())
            .is_some_and(|w| w.chrome.command_bar.open),
        "clicking the URL side opens the command bar"
    );

    let _ = browser.handle.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::CloseOverlays, window, cx)
    });
    browser.redraw(cx);

    point_at(&browser, cx, "arc-address-actions");
    assert!(browser.bounds(cx, "field-site-trailing").is_some());
    assert!(
        browser.bounds(cx, "toolbar-extensions").is_some(),
        "excess pinned extensions collapse into the single overflow button"
    );
    assert!(
        browser.bounds(cx, "toolbar-action:a").is_none(),
        "default 190 pt sidebar keeps at most one extension/overflow slot"
    );
    let text = browser.drawn(cx, "arc-address-text");
    assert!(
        f32::from(text.size.width) >= 82.0,
        "URL text keeps at least the reserved floor even with actions open: got {:?}",
        text.size.width
    );

    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(url_left, None, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "field-site-trailing").is_none(),
        "moving back onto the URL text collapses trailing buttons"
    );
}
