use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Popover;
use ardia_state::{Action, ProfileId};
use gpui::TestAppContext;

use super::support::{Browser, popover};
use super::usage_sharing::sharing_on;
use crate::UiHost;
use crate::msg::Msg;
use crate::pages::bookmarks::edits;

fn toggle(browser: &Browser, cx: &mut TestAppContext, popover: Popover) {
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::TogglePopover(popover), window, cx)
    });
    cx.run_until_parked();
    browser.redraw(cx);
}

fn leave(browser: &Browser, cx: &mut TestAppContext) {
    browser.visual(cx).deactivate_window();
    cx.run_until_parked();
    browser.redraw(cx);
}

fn come_back(browser: &Browser, cx: &mut TestAppContext) {
    browser.update(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    browser.redraw(cx);
}

fn profile(browser: &Browser) -> ProfileId {
    browser
        .state()
        .tab(browser.active().as_str())
        .expect("a tab")
        .profile_id
        .clone()
}

#[gpui::test]
fn switching_to_another_app_closes_each_site_panel_and_downloads_and_it_stays_closed(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("popover-closes-on-deactivate");
    let browser = Browser::open(cx);
    for shown in [
        Popover::Downloads,
        Popover::SiteControls,
        Popover::Zoom,
        Popover::BlockedPopups,
        Popover::Custom(crate::site::render::HIDDEN_ELEMENTS_POPOVER.into()),
    ] {
        come_back(&browser, cx);
        toggle(&browser, cx, shown.clone());
        assert_eq!(popover(&browser), Some(shown.clone()));
        let _ = sharing.taken();
        leave(&browser, cx);
        assert_eq!(
            popover(&browser),
            None,
            "{shown:?} closes when the app is left"
        );
        assert_eq!(sharing.take_one("popover_closes_on_deactivate"), 1);
        come_back(&browser, cx);
        assert_eq!(popover(&browser), None, "{shown:?} stays closed on return");
    }
}

#[gpui::test]
fn leaving_with_nothing_open_counts_nothing(cx: &mut TestAppContext) {
    let sharing = sharing_on("popover-closes-on-deactivate-idle");
    let browser = Browser::open(cx);
    let _ = sharing.taken();
    leave(&browser, cx);
    assert_eq!(sharing.take_one("popover_closes_on_deactivate"), 0);
}

#[gpui::test]
fn a_sheet_or_child_window_taking_key_closes_the_popover_as_a_transient_popover_does(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    toggle(&browser, cx, Popover::Downloads);
    leave(&browser, cx);
    assert_eq!(popover(&browser), None);
}

#[gpui::test]
fn minimizing_and_restoring_the_window_closes_downloads(cx: &mut TestAppContext) {
    let sharing = sharing_on("popover-closes-on-minimize");
    let browser = Browser::open(cx);
    toggle(&browser, cx, Popover::Downloads);
    let _ = sharing.taken();
    leave(&browser, cx);
    come_back(&browser, cx);
    assert_eq!(
        popover(&browser),
        None,
        "the panel is gone after the restore"
    );
    assert_eq!(sharing.take_one("popover_closes_on_deactivate"), 1);
}

#[gpui::test]
fn a_panel_opened_after_the_window_lost_key_is_neither_closed_nor_counted(cx: &mut TestAppContext) {
    let sharing = sharing_on("popover-closes-after-queued-leave");
    let browser = Browser::open(cx);
    leave(&browser, cx);
    let _ = sharing.taken();
    let window_id = browser.window.clone();
    browser.update(cx, |view, window, cx| {
        let _ = view.host.store().dispatch(Action::SetPopover {
            window: window_id,
            popover: Some(Popover::Downloads),
        });
        view.window_left_key(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(popover(&browser), Some(Popover::Downloads));
    assert_eq!(sharing.take_one("popover_closes_on_deactivate"), 0);
}

#[gpui::test]
fn leaving_keeps_the_command_bar_and_closes_the_popover(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-l");
    assert!(browser.view(cx, |view| view.panel().is_open()));
    browser.set_popover(cx, Some(Popover::Downloads));
    browser.redraw(cx);
    assert_eq!(popover(&browser), Some(Popover::Downloads));
    assert!(browser.view(cx, |view| view.panel().is_open()));
    leave(&browser, cx);
    assert!(
        browser.view(cx, |view| view.panel().is_open()),
        "the command bar stays, as before"
    );
    assert_eq!(popover(&browser), None);
}

#[gpui::test]
fn switching_to_another_app_closes_a_bookmarks_bar_folder_menu(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = profile(&browser);
    let store = browser.host.store();
    let folder = edits::add_folder_to_bar(store, &profile, "Work").expect("a folder");
    edits::add_url(
        store,
        &profile,
        &folder,
        None,
        "Inside",
        "https://inside.example/",
    )
    .expect("a bookmark");
    browser.patch(cx, SettingsPatch::new().set("bookmarksBar", "always"));
    browser.click(cx, "bookmarks-bar-item:Work");
    assert!(browser.bounds(cx, "bookmark-folder-menu:0").is_some());
    leave(&browser, cx);
    let open = cx.update(|cx| {
        crate::bookmarks_bar::ui_for(&browser.window, cx)
            .read(cx)
            .menu_open()
    });
    assert!(!open, "the folder menu closes when the app is left");
}

#[gpui::test]
fn switching_to_another_app_closes_a_pinned_folder_panel(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.example/");
    let b = browser.new_tab(cx, "https://b.example/");
    for tab in [&a, &b] {
        browser.set_pin(cx, tab, Some(TabPin::TILE));
    }
    browser.act(
        cx,
        Action::AddToTileFolder {
            tabs: vec![b],
            onto: a.clone(),
            before: None,
        },
    );
    let folder = browser
        .state()
        .tab(a.as_str())
        .and_then(|t| t.pin.as_ref().and_then(TabPin::folder).cloned())
        .expect("a folder");
    crate::sidebar::folders::toggle_folder_panel(
        browser.window.clone(),
        folder.id,
        Some(browser.active()),
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "folder-panel").is_some());
    leave(&browser, cx);
    assert!(browser.bounds(cx, "folder-panel").is_none());
}

#[gpui::test]
fn a_broad_host_refresh_with_no_key_change_closes_nothing(cx: &mut TestAppContext) {
    let sharing = sharing_on("popover-closes-broad-refresh");
    let browser = Browser::open(cx);
    leave(&browser, cx);
    browser.set_popover(cx, Some(Popover::Downloads));
    browser.redraw(cx);
    let _ = sharing.taken();
    browser
        .host
        .host_signal()
        .expect("a host signal")
        .emit(crate::host_data::HostTopics::ALL);
    cx.run_until_parked();
    assert_eq!(
        popover(&browser),
        Some(Popover::Downloads),
        "a passkey reply or any broad refresh is not a key change"
    );
    assert_eq!(sharing.take_one("popover_closes_on_deactivate"), 0);
}

#[gpui::test]
fn a_popover_committed_after_the_window_last_drew_is_neither_cleared_nor_counted(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("popover-closes-stale-snapshot");
    let browser = Browser::open(cx);
    let tab = browser.active();
    leave(&browser, cx);
    toggle(&browser, cx, Popover::Downloads);
    let _ = sharing.taken();
    let cast = Popover::Cast(tab, 0);
    let window_id = browser.window.clone();
    let committed = cast.clone();
    browser.update(cx, |view, window, cx| {
        let _ = view.host.store().dispatch(Action::SetPopover {
            window: window_id,
            popover: Some(committed),
        });
        view.window_left_key(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(popover(&browser), Some(cast));
    assert_eq!(sharing.take_one("popover_closes_on_deactivate"), 0);
}

#[gpui::test]
fn nothing_is_counted_when_the_store_already_closed_the_popover(cx: &mut TestAppContext) {
    let sharing = sharing_on("popover-closes-already-closed");
    let browser = Browser::open(cx);
    leave(&browser, cx);
    toggle(&browser, cx, Popover::SiteControls);
    let _ = sharing.taken();
    let window_id = browser.window.clone();
    browser.update(cx, |view, window, cx| {
        let _ = view.host.store().dispatch(Action::SetPopover {
            window: window_id,
            popover: None,
        });
        view.window_left_key(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(popover(&browser), None);
    assert_eq!(sharing.take_one("popover_closes_on_deactivate"), 0);
}

#[gpui::test]
fn switching_to_another_app_closes_the_back_history_menu(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    let steps = ["https://one.example/", "https://two.example/"]
        .iter()
        .enumerate()
        .map(|(i, url)| crate::window::page_overlays::NavigationStep {
            url: (*url).into(),
            title: String::new(),
            current: i == 1,
        })
        .collect();
    let staged_tab = tab.clone();
    browser.host.stage(move |staged| {
        staged.navigation.insert(staged_tab, steps);
    });
    browser.update(cx, |view, window, cx| {
        view.handle(
            Msg::PaneOverlay(
                crate::window::page_overlays::PaneOverlayMsg::ToggleHistory {
                    tab,
                    direction: crate::window::page_overlays::HistoryDirection::Back,
                    anchor: None,
                },
            ),
            window,
            cx,
        )
    });
    cx.run_until_parked();
    assert!(browser.view(cx, |view| view.overlays.history_open()));
    leave(&browser, cx);
    assert!(
        !browser.view(cx, |view| view.overlays.history_open()),
        "the history menu closes when the app is left"
    );
}

#[gpui::test]
fn switching_to_another_app_closes_the_tab_icon_picker(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.update(cx, |view, window, cx| {
        crate::sidebar::icon_picker::open(
            view,
            crate::sidebar::icon_picker::Target::Tab(tab),
            window,
            cx,
        )
    });
    cx.run_until_parked();
    assert!(crate::sidebar::icon_picker::is_open(
        browser.window.as_str()
    ));
    leave(&browser, cx);
    assert!(
        !crate::sidebar::icon_picker::is_open(browser.window.as_str()),
        "the icon picker closes when the app is left"
    );
}
