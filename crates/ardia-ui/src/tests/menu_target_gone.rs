use ardia_state::{Action, GroupId, TabId};
use gpui::{TestAppContext, point, px};

use super::support::Browser;
use crate::msg::{MenuTarget, Msg};

fn open_menu(browser: &Browser, cx: &mut TestAppContext, target: MenuTarget) {
    browser.update(cx, |view, window, cx| {
        view.handle(
            Msg::Menu(Some((target.clone(), point(px(60.), px(80.))))),
            window,
            cx,
        )
    });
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
    browser.close_tabs(cx, vec![tab]);
}

fn grouped(browser: &Browser, cx: &mut TestAppContext) -> GroupId {
    let tab = browser.new_tab(cx, "https://grouped.example/");
    browser.create_group(cx, vec![tab.clone()], "Work");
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
    browser.upsert_download(
        cx,
        ardia_state::downloads::Download {
            id: ardia_state::DownloadId::new("image-1"),
            url: "https://images.example/1.png".into(),
            filename: "1.png".into(),
            path: "/tmp/1.png".into(),
            state: ardia_state::downloads::DownloadState::Finished,
            failure_reason: None,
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
    browser.create_profile(cx, "Work", None);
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

fn live_folder_with_a_review(browser: &Browser) {
    let folder: ardia_state::live::LiveFolder = serde_json::from_value(serde_json::json!({
        "id": "lf-reviews",
        "profileId": ardia_state::ids::DEFAULT_PROFILE_ID,
        "kind": "pullRequests",
        "name": "Reviews",
        "sources": ["github"],
    }))
    .expect("a live folder");
    let mut live = ardia_state::live::LiveState::default();
    live.folder_order.push(folder.id.clone());
    live.items.insert(
        folder.id.clone(),
        vec![
            serde_json::from_value(serde_json::json!({
                "id": "pr-1",
                "source": "github",
                "title": "Fix the menu",
                "url": "https://github.com/acme/app/pull/1",
            }))
            .expect("a live item"),
        ],
    );
    live.folders.insert(folder.id.clone(), folder);
    browser.host.set_live(live);
}

#[gpui::test]
fn a_live_folder_menu_closes_when_its_folder_is_removed(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    live_folder_with_a_review(&browser);
    open_menu(&browser, cx, MenuTarget::LiveFolder("lf-reviews".into()));
    browser.host.sync_live(Default::default());
    cx.run_until_parked();
    assert_menu_closed(&browser, cx, "live folder", "live folder");
}

#[gpui::test]
fn a_live_item_menu_closes_when_its_item_leaves_the_folder(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    live_folder_with_a_review(&browser);
    open_menu(
        &browser,
        cx,
        MenuTarget::LiveItem {
            folder: "lf-reviews".into(),
            item: "pr-1".into(),
            tab: None,
        },
    );
    browser.host.sync_live(Default::default());
    cx.run_until_parked();
    assert_menu_closed(&browser, cx, "live item", "item");
}

fn extension(id: &str) -> crate::host_data::ExtensionItem {
    crate::host_data::ExtensionItem {
        id: id.into(),
        name: "Alpha".into(),
        enabled: true,
        ..Default::default()
    }
}

#[gpui::test]
fn an_extension_menu_closes_when_its_extension_is_removed(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser
        .host
        .set_extensions(vec![extension("a"), extension("b")]);
    open_menu(&browser, cx, MenuTarget::Extension("a".into()));
    browser.host.set_extensions(vec![extension("b")]);
    cx.run_until_parked();
    assert_menu_closed(&browser, cx, "extension", "extension");
}

fn tile_folder(browser: &Browser, cx: &mut TestAppContext) -> (String, Vec<TabId>) {
    let tabs: Vec<TabId> = ["https://one.example/", "https://two.example/"]
        .into_iter()
        .map(|url| browser.new_tab(cx, url))
        .collect();
    for tab in &tabs {
        browser.set_pin(cx, tab, Some(ardia_state::model::TabPin::TILE));
    }
    browser.act(
        cx,
        Action::AddToTileFolder {
            tabs: tabs[1..].to_vec(),
            onto: tabs[0].clone(),
            before: None,
        },
    );
    let state = browser.state();
    let Some(ardia_state::model::TabPin::Tile { folder: Some(made) }) =
        &state.tab(tabs[0].as_str()).expect("the tile").pin
    else {
        panic!("the tabs are pinned in a tile folder");
    };
    (made.id.clone(), tabs)
}

fn check_tile_folder(cx: &mut TestAppContext, target: fn(String) -> MenuTarget) {
    let browser = Browser::open(cx);
    let (folder, tabs) = tile_folder(&browser, cx);
    open_menu(&browser, cx, target(folder));
    browser.set_pin(cx, &tabs[0], None);
    browser.redraw(cx);
    assert!(
        browser.view(cx, |view| view.ui().menu.is_some()),
        "a folder that keeps a tab keeps its menu"
    );
    browser.set_pin(cx, &tabs[1], None);
    assert_menu_closed(&browser, cx, "tile folder", "last tab");
}

#[gpui::test]
fn a_tile_folder_menu_closes_when_the_folder_empties(cx: &mut TestAppContext) {
    check_tile_folder(cx, MenuTarget::TileFolder);
}

#[gpui::test]
fn a_tile_folder_actions_menu_closes_when_the_folder_empties(cx: &mut TestAppContext) {
    check_tile_folder(cx, MenuTarget::TileFolderActions);
}

#[gpui::test]
fn a_site_menu_closes_when_its_tab_closes(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let second = browser.new_tab(cx, "https://second.example/");
    open_menu(
        &browser,
        cx,
        MenuTarget::Site(crate::site::menus::SiteMenu::More(second.clone())),
    );
    close_tab(&browser, cx, second);
    assert_menu_closed(&browser, cx, "site", "tab");
}
