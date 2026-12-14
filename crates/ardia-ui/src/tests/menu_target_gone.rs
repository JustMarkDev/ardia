use ardia_state::{Action, GroupId, TabId};
use gpui::{TestAppContext, point, px};

use super::support::Browser;
use crate::msg::{MenuTarget, Msg};

fn open_menu(browser: &Browser, cx: &mut TestAppContext, target: MenuTarget) {
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(
                Msg::Menu(Some((target.clone(), point(px(60.), px(80.))))),
                window,
                cx,
            )
        })
        .expect("open");
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "context-menu").is_some(),
        "the {target:?} menu is drawn before its target goes away"
    );
}

fn assert_menu_closed(browser: &Browser, cx: &mut TestAppContext, menu: &str, target: &str) {
    browser.redraw(cx);
    assert!(
        browser.view(cx, |view| view.ui().menu.is_none()),
        "the {menu} menu closes when its {target} goes away"
    );
    assert!(
        browser.bounds(cx, "context-menu").is_none(),
        "no empty {menu} menu stays drawn"
    );
}

fn close_tab(browser: &Browser, cx: &mut TestAppContext, tab: TabId) {
    browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![tab],
            last_closes_window: false,
        },
    );
}

fn grouped(browser: &Browser, cx: &mut TestAppContext) -> GroupId {
    let tab = browser.new_tab(cx, "https://grouped.example/");
    browser.act(
        cx,
        Action::CreateGroup {
            tabs: vec![tab.clone()],
            name: "Work".into(),
        },
    );
    browser
        .state()
        .group_of(tab.as_str())
        .expect("grouped")
        .id
        .clone()
}

#[gpui::test]
fn a_tab_menu_closes_when_its_tab_closes(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let second = browser.new_tab(cx, "https://second.example/");
    open_menu(&browser, cx, MenuTarget::Tab(second.clone()));
    close_tab(&browser, cx, second);
    assert_menu_closed(&browser, cx, "tab", "tab");
}

#[gpui::test]
fn an_address_menu_closes_when_its_tab_closes(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let second = browser.new_tab(cx, "https://second.example/");
    open_menu(&browser, cx, MenuTarget::UrlBar(second.clone(), None));
    close_tab(&browser, cx, second);
    assert_menu_closed(&browser, cx, "address", "tab");
}

#[gpui::test]
fn a_reload_menu_closes_when_its_tab_closes(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let second = browser.new_tab(cx, "https://second.example/");
    open_menu(&browser, cx, MenuTarget::Reload(second.clone()));
    close_tab(&browser, cx, second);
    assert_menu_closed(&browser, cx, "reload", "tab");
}

#[gpui::test]
fn a_group_menu_closes_when_its_group_is_deleted(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let group = grouped(&browser, cx);
    open_menu(&browser, cx, MenuTarget::Group(group.clone()));
    browser.act(cx, Action::DeleteGroup { group });
    assert_menu_closed(&browser, cx, "group", "group");
}

#[gpui::test]
fn a_strip_folder_menu_closes_when_its_group_is_deleted(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let group = grouped(&browser, cx);
    open_menu(&browser, cx, MenuTarget::StripFolder(group.clone()));
    browser.act(cx, Action::DeleteGroup { group });
    assert_menu_closed(&browser, cx, "strip folder", "group");
}

#[gpui::test]
fn a_download_menu_closes_when_its_download_is_removed(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpsertDownload {
            download: Box::new(ardia_state::downloads::Download {
                id: ardia_state::DownloadId::new("image-1"),
                url: "https://images.example/1.png".into(),
                filename: "1.png".into(),
                path: "/tmp/1.png".into(),
                state: ardia_state::downloads::DownloadState::Finished,
                paused: false,
                dangerous: None,
                received: 25.0,
                total: 25.0,
                speed: 0.0,
                mime_type: "image/png".into(),
                profile: None,
                off_the_record: None,
                staging: None,
                start_time: None,
                file: None,
                extra: Default::default(),
            }),
        },
    );
    open_menu(&browser, cx, MenuTarget::Download("image-1".into()));
    browser.act(
        cx,
        Action::RemoveDownload {
            id: "image-1".into(),
        },
    );
    assert_menu_closed(&browser, cx, "download", "download");
}

#[gpui::test]
fn a_profile_menu_closes_when_its_profile_is_deleted(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        },
    );
    let work = browser
        .state()
        .profile_order
        .last()
        .cloned()
        .expect("a second profile");
    open_menu(&browser, cx, MenuTarget::ProfileItem(work.clone()));
    browser.act(cx, Action::DeleteProfile { profile: work });
    assert_menu_closed(&browser, cx, "profile", "profile");
}

#[gpui::test]
fn a_tab_menu_stays_open_while_its_tab_lives(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second.example/");
    open_menu(&browser, cx, MenuTarget::Tab(first));
    close_tab(&browser, cx, second);
    browser.redraw(cx);
    assert!(
        browser.view(cx, |view| view.ui().menu.is_some()),
        "closing another tab leaves this tab's menu open"
    );
}
