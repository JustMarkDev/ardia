use ardia_state::model::TabPin;
use ardia_state::settings::BookmarksBar;
use ardia_state::{Action, GroupId, TabId};
use gpui::{TestAppContext, point, px};

use super::support::{Browser, remove_default_containers, window_of};
use crate::icon_picker::symbols::{assert_draws_own_bundled_glyph, fallback_icon};
use crate::msg::{MenuTarget, Msg};
use crate::popovers::context_menu::{MenuEntry, find, titles};
use crate::popovers::menu_items::{
    GROUP_SYMBOLS, SIDEBAR_SYMBOLS, group_menu, multi_tab_menu, profile_menu, sidebar_menu,
    tab_or_selection, with_symbols,
};
use crate::primitives::icons::Icon;

fn tab_titles(browser: &Browser, tab: &TabId) -> Vec<String> {
    let state = browser.state();
    titles(&tab_or_selection(&state, &window_of(browser, &state), tab))
}

fn submenu_titles(entries: &[MenuEntry], path: &[&str]) -> Vec<String> {
    match find(entries, path) {
        Some(MenuEntry::Submenu(sub)) => titles(&sub.children),
        other => panic!("{path:?} is not a submenu: {other:?}"),
    }
}

#[gpui::test]
fn the_tab_menu_matches_the_old_sections(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    remove_default_containers(&browser, cx);
    let tab = browser.active();
    assert_eq!(
        tab_titles(&browser, &tab),
        [
            "Copy Link",
            "Duplicate",
            "Open in Split View",
            "Mute Tab",
            "Mute Site",
            "-",
            "Pin Tab",
            "Move to",
            "Bookmark Tab…",
            "-",
            "Customize",
            "Sleep Other Tabs",
            "-",
            "Close Tab",
            "Close Tabs",
        ]
    );
    match find(
        &tab_or_selection(
            &browser.state(),
            &window_of(&browser, &browser.state()),
            &tab,
        ),
        &["Sleep Other Tabs"],
    ) {
        Some(MenuEntry::Item(item)) => assert!(!item.enabled),
        other => panic!("sleep others: {other:?}"),
    }
    let state = browser.state();
    let entries = tab_or_selection(&state, &window_of(&browser, &state), &tab);
    assert_eq!(
        submenu_titles(&entries, &["Move to"]),
        ["Top Apps", "-", "New Group", "-", "Profile", "Window"]
    );
    let customize: &[&str] = if cfg!(target_os = "macos") {
        &["Rename…", "Change Icon…", "-", "Open in WebKit"]
    } else {
        &["Rename…", "Change Icon…"]
    };
    assert_eq!(submenu_titles(&entries, &["Customize"]), customize);
    assert_eq!(
        submenu_titles(&entries, &["Close Tabs"]),
        ["Close Other Tabs", "Close Tabs Below", "Close Tabs Above"]
    );
    match find(&entries, &["Close Tabs", "Close Other Tabs"]) {
        Some(MenuEntry::Item(item)) => assert!(!item.enabled),
        other => panic!("close others: {other:?}"),
    }
}

#[gpui::test]
fn a_top_app_offers_its_pinned_section_and_no_split(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.set_pin(cx, &tab, Some(TabPin::TILE));
    let list = tab_titles(&browser, &tab);
    assert!(list.contains(&"Unpin from Top Apps".to_owned()));
    assert!(!list.contains(&"Open in Split View".to_owned()));
    assert!(!list.contains(&"Sleep Other Tabs".to_owned()));
    assert!(!list.contains(&"Close Tab".to_owned()));
    let state = browser.state();
    let entries = tab_or_selection(&state, &window_of(&browser, &state), &tab);
    let moves = submenu_titles(&entries, &["Move to"]);
    assert!(moves[0].starts_with("Pinned in "), "{moves:?}");
}

#[gpui::test]
fn a_pinned_tabs_customize_menu_offers_reopen_at_pinned_url_and_toggles_its_own_choice(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.set_pin(cx, &tab, Some(TabPin::TILE));
    let reopen = |browser: &Browser| {
        let state = browser.state();
        let entries = tab_or_selection(&state, &window_of(browser, &state), &tab);
        match find(&entries, &["Customize", "Reopen at Pinned URL"]) {
            Some(MenuEntry::Item(item)) => item.clone(),
            other => panic!("reopen item: {other:?}"),
        }
    };
    let item = reopen(&browser);
    assert!(item.checked, "on by default, from the setting");
    let Some(Msg::Store(toggle)) = item.msgs.first().cloned() else {
        panic!("the item toggles through the store: {:?}", item.msgs);
    };
    assert_eq!(toggle, Action::ToggleReopenAtPinnedUrl { tab: tab.clone() });
    browser.act(cx, toggle.clone());
    assert!(!reopen(&browser).checked, "the tab's own choice wins");
    browser.act(cx, toggle);
    assert!(
        reopen(&browser).checked,
        "a choice made from a stale menu still flips what is there now"
    );
}

#[gpui::test]
fn a_selection_gets_the_multi_tab_menu(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let second = browser.new_tab(cx, "https://example.org/b");
    browser.new_tab(cx, "https://example.net/c");
    browser.select_tabs(cx, vec![first.clone(), second.clone()]);
    assert_eq!(
        tab_titles(&browser, &second),
        [
            "Copy 2 Links",
            "Duplicate 2 Tabs",
            "-",
            "Pin 2 Tabs",
            "New Group with 2 Tabs",
            "Move to",
            "-",
            "Sleep Selected Tabs",
            "Sleep Other Tabs",
            "-",
            "Close 2 Tabs",
            "Close Other Tabs",
        ]
    );
    let state = browser.state();
    let entries = multi_tab_menu(&state, &window_of(&browser, &state), &[first, second]);
    match find(&entries, &["Copy 2 Links"]) {
        Some(MenuEntry::Item(item)) => {
            let alternate = item.alternate.as_ref().expect("markdown alternate");
            assert_eq!(&*alternate.title, "Copy 2 Links as Markdown");
            match &alternate.msgs[0] {
                Msg::Copy(text) => assert!(text.starts_with("- ["), "{text}"),
                other => panic!("{other:?}"),
            }
        }
        other => panic!("{other:?}"),
    }
}

#[gpui::test]
fn the_group_menu_matches_the_old_sections(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.create_group(cx, vec![tab.clone()], "Work");
    let state = browser.state();
    let group: GroupId = state.group_of(tab.as_str()).expect("grouped").id.clone();
    let entries = group_menu(&state, &window_of(&browser, &state), &group, false);
    assert_eq!(
        titles(&entries),
        [
            "New Tab in Group",
            "Rename…",
            "Copy All Links",
            "Duplicate Group",
            "-",
            "Pin Group",
            "Move to",
            "Customize",
            "Sort Tabs",
            "-",
            "Sleep Tabs",
            "Ungroup",
            "Close Group",
        ]
    );
    assert_eq!(
        submenu_titles(&entries, &["Customize"]),
        ["Add Icon…", "Color", "-", "New Nested Group"]
    );
    assert_eq!(
        submenu_titles(&entries, &["Customize", "Color"])[..4],
        ["None", "Neutral", "Match Site Color", "-"]
    );
}

#[gpui::test]
fn match_site_color_picks_the_group_colour_nearest_its_page(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.create_group(cx, vec![tab.clone()], "Work");
    let state = browser.state();
    let group: GroupId = state.group_of(tab.as_str()).expect("grouped").id.clone();
    let matched = |state: &ardia_state::BrowserState| {
        let entries = group_menu(state, &window_of(&browser, state), &group, false);
        let Some(crate::popovers::context_menu::MenuEntry::Submenu(customize)) =
            crate::popovers::context_menu::find(&entries, &["Customize"])
        else {
            panic!("no Customize menu");
        };
        let Some(crate::popovers::context_menu::MenuEntry::Item(item)) =
            crate::popovers::context_menu::find(
                &customize.children,
                &["Color", "Match Site Color"],
            )
        else {
            panic!("no Match Site Color item");
        };
        item.clone()
    };
    assert!(!matched(&state).enabled, "no site colour yet");
    browser.act(
        cx,
        Action::UpdatePage {
            tab,
            update: ardia_state::actions::PageUpdate {
                theme_color: Some(Some(ardia_theme::color::RgbaColor::hex(0x1DA1F2))),
                ..Default::default()
            },
        },
    );
    let item = matched(&browser.state());
    assert!(item.enabled);
    assert!(item.msgs.iter().any(|msg| matches!(
        msg,
        crate::msg::Msg::Store(Action::UpdateGroup { patch, .. })
            if patch.color == Some(Some(ardia_state::groups::GroupColor::Blue))
    )));
    use crate::popovers::menu_items::nearest_group_color;
    use ardia_state::groups::GroupColor;
    use ardia_theme::color::RgbaColor;
    assert_eq!(
        nearest_group_color(RgbaColor::hex(0xFF0000)),
        Some(GroupColor::Red)
    );
    assert_eq!(
        nearest_group_color(RgbaColor::hex(0x808080)),
        None,
        "grey has no hue"
    );
    assert_eq!(
        nearest_group_color(RgbaColor::hex(0x050505)),
        None,
        "too dark"
    );
}

#[gpui::test]
fn the_sidebar_and_profile_menus_match_the_old_ones(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    remove_default_containers(&browser, cx);
    let state = browser.state();
    let window = window_of(&browser, &state);
    let sidebar = sidebar_menu(&state, &window);
    assert_eq!(
        titles(&sidebar),
        [
            "New Tab",
            "New Tab in Split View",
            "Reopen Closed Tab",
            "-",
            "New Group",
            "New Live Folder",
            "Sort Tabs",
            "-",
            "Browser Layout",
            "-",
            "Close Duplicate Tabs",
            "Close All Tabs",
        ]
    );
    let layout = submenu_titles(&sidebar, &["Browser Layout"]);
    assert_eq!(
        layout[..3],
        ["Sidebar on Left", "Sidebar on Right", "Top Tab Bar"]
    );
    assert!(layout.contains(&"Minimalism Mode".to_owned()));
    assert_eq!(
        submenu_titles(&sidebar, &["New Live Folder"]),
        ["Pull Requests", "Documents"]
    );
    let profiles = titles(&profile_menu(&state, &window));
    assert_eq!(
        profiles[profiles.len() - 3..],
        ["-", "New Profile…", "Manage Profiles…"]
    );
}

#[gpui::test]
fn the_incognito_sidebar_menu_has_no_live_folder(cx: &mut TestAppContext) {
    let browser = Browser::open_kind(cx, ardia_state::windows::WindowKind::Incognito, |_| {});
    let state = browser.state();
    let window = window_of(&browser, &state);
    let sidebar = sidebar_menu(&state, &window);
    assert!(!titles(&sidebar).contains(&"New Live Folder".to_owned()));
}

#[gpui::test]
fn clicking_a_menu_item_runs_it_and_closes_the_menu(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    let before = browser.tab_count();
    browser.update(cx, |view, window, cx| {
        view.handle(
            Msg::Menu(Some((
                MenuTarget::Tab(tab.clone()),
                point(px(60.), px(80.)),
            ))),
            window,
            cx,
        )
    });
    browser.redraw(cx);
    assert!(browser.bounds(cx, "context-menu").is_some());
    browser.click(cx, "menu-duplicate");
    assert_eq!(browser.tab_count(), before + 1);
    assert!(browser.bounds(cx, "context-menu").is_none());
}

#[gpui::test]
fn commands_follow_the_old_handlers(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let second = browser.new_tab(cx, "https://example.org/b");
    let run = |cx: &mut TestAppContext, id: &'static str| {
        browser.update(cx, |view, window, cx| view.run_command(id, window, cx));
        cx.run_until_parked();
    };
    run(cx, "toggleBookmarksBar");
    assert_eq!(browser.state().settings.bookmarks_bar, BookmarksBar::Always);
    run(cx, "setBookmarksBar:never");
    assert_eq!(browser.state().settings.bookmarks_bar, BookmarksBar::Never);
    run(cx, "toggleMinimalism");
    assert!(browser.state().settings.minimalism_mode);
    let compact = browser.state().settings.compact_toolbar;
    run(cx, "toggleCompactToolbar");
    assert_eq!(browser.state().settings.compact_toolbar, compact);
    run(cx, "toggleMinimalism");
    let count = browser.tab_count();
    run(cx, "cleanUpTabs");
    assert_eq!(browser.tab_count(), count);
    browser.select_tabs(cx, vec![first.clone(), second.clone()]);
    run(cx, "closeTab");
    let state = browser.state();
    assert!(state.tab(first.as_str()).is_none() && state.tab(second.as_str()).is_none());
    assert!(
        state
            .window(browser.window.as_str())
            .is_none_or(|w| w.chrome.selection.is_empty())
    );
}

#[gpui::test]
fn prompt_buttons_send_the_answers_the_host_understands(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.act(
        cx,
        Action::SetPrompts {
            tab: tab.clone(),
            prompts: vec![ardia_state::tabs::SitePrompt::Autofill {
                kind: ardia_state::tabs::AutofillKind::Address,
            }],
        },
    );
    browser.redraw(cx);
    browser.click(cx, "autofill-fill");
    assert!(browser.host.calls().iter().any(|call| matches!(
        call,
        crate::mock::HostCall::Autofill {
            action: ardia_engine::AutofillPromptAction::Accept,
            ..
        }
    )));
    browser.act(
        cx,
        Action::SetPrompts {
            tab,
            prompts: vec![ardia_state::tabs::SitePrompt::SavePassword {
                origin: "https://login.example".into(),
                username: "ada".into(),
            }],
        },
    );
    browser.redraw(cx);
    browser.click(cx, "password-not-now");
    assert!(browser.host.calls().iter().any(|call| matches!(
        call,
        crate::mock::HostCall::Password {
            action: ardia_engine::PasswordPromptAction::Dismiss,
            ..
        }
    )));
}

#[gpui::test]
fn site_controls_show_more_in_a_native_menu(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.update(cx, |view, window, cx| {
        view.handle(
            Msg::TogglePopover(ardia_state::windows::Popover::SiteControls),
            window,
            cx,
        )
    });
    browser.redraw(cx);
    assert_eq!(
        browser.bounds(cx, "site-share").is_some(),
        ardia_state::commands::Command::Share.refusal().is_none()
    );
    assert!(browser.bounds(cx, "site-blocker").is_some());
    let more = browser.pick_from_menu(cx, "site-more", None);
    assert!(more.iter().any(|item| item.title == "Site Settings…"));
    assert!(
        browser.bounds(cx, "site-controls").is_some(),
        "the panel stays open under the menu"
    );
}

#[gpui::test]
fn the_group_move_menu_keeps_the_group_together(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.create_group(cx, vec![tab.clone()], "Work");
    let state = browser.state();
    let group: GroupId = state.group_of(tab.as_str()).expect("grouped").id.clone();
    let entries = group_menu(&state, &window_of(&browser, &state), &group, false);
    assert_eq!(
        submenu_titles(&entries, &["Move to"]),
        ["Profile", "Window", "Bookmarks Bar"]
    );
    match find(&entries, &["Move to", "Window", "New Window"]) {
        Some(MenuEntry::Item(item)) => assert_eq!(
            item.msgs,
            [Msg::MoveGroupToWindow {
                group: group.clone(),
                window: None
            }]
        ),
        other => panic!("{other:?}"),
    }
    match find(&entries, &["Move to", "Bookmarks Bar"]) {
        Some(MenuEntry::Item(item)) => {
            assert_eq!(item.msgs, [Msg::GroupToBookmarksBar(group)])
        }
        other => panic!("{other:?}"),
    }
}

#[gpui::test]
fn the_group_profile_menu_moves_the_whole_group(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.create_profile(cx, "Work", None);
    browser.create_group(cx, vec![tab.clone()], "Shared");
    let state = browser.state();
    let group: GroupId = state.group_of(tab.as_str()).expect("grouped").id.clone();
    let work = state.profile_order[1].clone();
    let entries = group_menu(&state, &window_of(&browser, &state), &group, false);
    for id in state.profile_order.iter() {
        let profile = state.profile(id.as_str()).unwrap();
        let Some(MenuEntry::Item(item)) = find(&entries, &["Move to", "Profile", &profile.name])
        else {
            panic!("missing profile {id}")
        };
        let accent = ardia_theme::profile_accent(profile.look());
        assert_eq!(
            item.swatch,
            Some(crate::primitives::theme_bridge::hsla(accent))
        );
    }
    match find(&entries, &["Move to", "Profile", "Work"]) {
        Some(MenuEntry::Item(item)) => assert_eq!(
            item.msgs,
            [Msg::Store(Action::MoveGroupToProfile {
                group,
                profile: work,
                background: false,
                place: None,
            })]
        ),
        other => panic!("{other:?}"),
    }
}

#[gpui::test]
fn an_open_reload_menu_follows_the_content_blocker(cx: &mut TestAppContext) {
    use crate::site::model::{BlockerStats, ContentBlockerView};
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.update(cx, |view, window, cx| {
        view.handle(
            Msg::Menu(Some((
                MenuTarget::Reload(tab.clone()),
                point(px(60.), px(80.)),
            ))),
            window,
            cx,
        )
    });
    browser.redraw(cx);
    assert!(browser.bounds(cx, "menu-blocking").is_some());
    browser.host.set_content_blocker(Some(ContentBlockerView {
        enabled: true,
        stats: BlockerStats {
            ready: true,
            enabled: true,
            ..BlockerStats::default()
        },
        ..ContentBlockerView::default()
    }));
    browser.redraw(cx);
    browser.click(cx, "menu-blocking");
    assert!(
        browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, crate::mock::HostCall::SiteAnswer(..))),
        "the item turned on once the blocker became ready"
    );
}

#[gpui::test]
fn move_to_pinned_on_a_top_apps_tile_unpins_it(cx: &mut gpui::TestAppContext) {
    let browser = super::support::Browser::open(cx);
    let tab = browser.active();
    browser.act(
        cx,
        ardia_state::Action::SetPin {
            tab: tab.clone(),
            pin: Some(ardia_state::model::TabPin::TILE),
        },
    );
    browser.keys(cx, "alt-shift-cmd-d");
    assert_eq!(
        browser
            .state()
            .tab(tab.as_str())
            .and_then(|t| t.pin.clone()),
        None,
        "a tile is unpinned, not made a row"
    );
    browser.keys(cx, "alt-shift-cmd-d");
    assert!(
        browser
            .state()
            .tab(tab.as_str())
            .and_then(|t| t.pin.clone())
            .is_some_and(|pin| !pin.is_tile())
    );
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn holding_option_in_the_profiles_menu_opens_a_profile_in_a_new_window(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    let state = browser.state();
    let window = window_of(&browser, &state);
    let menu = profile_menu(&state, &window);
    let alternates: Vec<(String, Option<String>, Option<String>)> = state
        .profile_order
        .iter()
        .map(|id| {
            let name = state
                .profile(id.as_str())
                .map(|p| p.name.clone())
                .unwrap_or_default();
            let Some(MenuEntry::Item(item)) = find(&menu, &[name.as_str()]) else {
                panic!("no item for {name}");
            };
            let alternate = item.alternate.as_deref().expect("an Option alternate");
            let runs = alternate.msgs.iter().find_map(|msg| match msg {
                Msg::Command(id) => Some(id.to_string()),
                _ => None,
            });
            (
                alternate.title.to_string(),
                alternate.shortcut.clone(),
                runs,
            )
        })
        .collect();
    let ids: Vec<String> = state
        .profile_order
        .iter()
        .map(|id| id.to_string())
        .collect();
    assert_eq!(
        alternates,
        [
            (
                "Personal \u{2197}".to_owned(),
                Some("⌃⌥1".to_owned()),
                Some(format!("newWindow:{}", ids[0])),
            ),
            (
                "Work \u{2197}".to_owned(),
                Some("⌃⌥2".to_owned()),
                Some(format!("newWindow:{}", ids[1])),
            ),
        ]
    );
    let little = crate::popovers::menu_items::profile_switch_items(&state, &window, false);
    assert!(
        little
            .iter()
            .all(|entry| matches!(entry, MenuEntry::Item(item) if item.alternate.is_none())),
        "Little Ardia's profile menu has no new-window alternates, as before"
    );
}

#[gpui::test]
fn sleep_other_and_selected_tabs_target_live_background_tabs(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let active = browser.active();
    let other_a = browser.new_tab(cx, "https://example.org/a");
    let other_b = browser.new_tab(cx, "https://example.net/b");
    let pinned = browser.new_tab(cx, "https://example.com/pin");
    browser.set_pin(cx, &pinned, Some(TabPin::Row));
    browser.activate_tab(cx, &active);
    for (idx, tab) in [&active, &other_a, &other_b, &pinned].iter().enumerate() {
        browser.update_page(
            cx,
            tab,
            ardia_state::PageUpdate {
                engine_tab_id: Some(Some(format!("engine-{idx}"))),
                ..Default::default()
            },
        );
    }

    let sleep_targets = |entries: &[MenuEntry], title: &str| -> (bool, Vec<TabId>, bool) {
        let Some(MenuEntry::Item(item)) = find(entries, &[title]) else {
            panic!("{title} missing");
        };
        let targets = item
            .msgs
            .iter()
            .find_map(|msg| match msg {
                Msg::SleepFromMenu(tabs) => Some(tabs.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let clears = item.msgs.iter().any(|msg| {
            matches!(
                msg,
                Msg::Store(Action::SelectTabs { tabs, .. }) if tabs.is_empty()
            )
        });
        (item.enabled, targets, clears)
    };

    let state = browser.state();
    let window = window_of(&browser, &state);
    let single = tab_or_selection(&state, &window, &active);
    let (enabled, targets, _) = sleep_targets(&single, "Sleep Other Tabs");
    assert!(enabled);
    assert_eq!(targets, vec![other_a.clone(), other_b.clone()]);

    let selected = vec![active.clone(), other_a.clone(), pinned.clone()];
    let multi = multi_tab_menu(&state, &window, &selected);
    let (sel_enabled, sel_targets, sel_clears) = sleep_targets(&multi, "Sleep Selected Tabs");
    assert!(sel_enabled);
    assert!(sel_clears);
    assert_eq!(sel_targets, vec![other_a.clone(), pinned.clone()]);

    let (other_enabled, other_targets, other_clears) = sleep_targets(&multi, "Sleep Other Tabs");
    assert!(other_enabled);
    assert!(other_clears);
    assert_eq!(other_targets, vec![other_b.clone()]);

    browser.sleep_tabs(cx, vec![other_a, other_b, pinned]);
    let state = browser.state();
    let window = window_of(&browser, &state);
    assert!(
        !sleep_targets(
            &tab_or_selection(&state, &window, &active),
            "Sleep Other Tabs"
        )
        .0
    );
    let multi = multi_tab_menu(&state, &window, &selected);
    assert!(!sleep_targets(&multi, "Sleep Selected Tabs").0);
    assert!(!sleep_targets(&multi, "Sleep Other Tabs").0);
}

fn drawn_and_named_glyphs(
    entries: &[MenuEntry],
    out: &mut Vec<(String, Option<Icon>, Option<Icon>)>,
) {
    for entry in entries {
        match entry {
            MenuEntry::Item(item) => {
                if let Some(symbol) = &item.symbol {
                    out.push((symbol.to_string(), item.icon, fallback_icon(symbol)));
                }
            }
            MenuEntry::Submenu(sub) => {
                if let Some(symbol) = &sub.symbol {
                    out.push((symbol.to_string(), sub.icon, fallback_icon(symbol)));
                }
                drawn_and_named_glyphs(&sub.children, out);
            }
            _ => {}
        }
    }
}

#[test]
fn new_tab_and_new_group_symbols_draw_their_own_bundled_glyph() {
    for name in ["plus.app", "folder.badge.plus"] {
        assert!(SIDEBAR_SYMBOLS.iter().any(|(_, symbol)| *symbol == name));
        assert_draws_own_bundled_glyph(name);
    }
}

#[gpui::test]
fn off_macos_menu_rows_draw_the_bundled_glyph_their_symbol_names(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let second = browser.new_tab(cx, "https://example.org/b");
    browser.create_group(cx, vec![first.clone()], "Work");
    let state = browser.state();
    let window = window_of(&browser, &state);
    let group: GroupId = state.group_of(first.as_str()).expect("grouped").id.clone();
    let mut rows = Vec::new();
    drawn_and_named_glyphs(
        &with_symbols(sidebar_menu(&state, &window), SIDEBAR_SYMBOLS),
        &mut rows,
    );
    drawn_and_named_glyphs(
        &with_symbols(group_menu(&state, &window, &group, false), GROUP_SYMBOLS),
        &mut rows,
    );
    drawn_and_named_glyphs(&tab_or_selection(&state, &window, &first), &mut rows);
    drawn_and_named_glyphs(&tab_or_selection(&state, &window, &second), &mut rows);
    browser.select_tabs(cx, vec![first, second.clone()]);
    let state = browser.state();
    drawn_and_named_glyphs(
        &tab_or_selection(&state, &window_of(&browser, &state), &second),
        &mut rows,
    );
    for symbol in ["plus.app", "folder.badge.plus"] {
        assert!(
            rows.iter().any(|(name, _, _)| name == symbol),
            "no menu row names {symbol}"
        );
    }
    let mismatched: Vec<_> = rows
        .into_iter()
        .filter(|(_, drawn, named)| named.is_some() && drawn != named)
        .collect();
    assert!(mismatched.is_empty(), "{mismatched:?}");
}

#[gpui::test]
fn show_profiles_menu_opens_under_the_profile_button(cx: &mut TestAppContext) {
    for (side, layout) in [("left", "sidebar"), ("right", "sidebar"), ("left", "top")] {
        let browser = Browser::open_with(cx, |host| {
            crate::UiHost::dispatch(
                host,
                Action::CreateProfile {
                    name: "Markets".into(),
                    color: None,
                    icon: None,
                },
            );
        });
        browser.patch(
            cx,
            ardia_state::settings::SettingsPatch::new()
                .set("sidebarSide", side)
                .set("tabLayout", layout),
        );
        browser.redraw(cx);
        let button = browser.drawn(cx, "profile-indicator");
        browser.run(cx, "openProfileMenu");
        browser.redraw(cx);
        let menu = browser.drawn(cx, "context-menu");
        let case = format!("{side} sidebar, {layout} tabs");
        assert!(
            menu.top() >= button.bottom() && menu.top() <= button.bottom() + px(8.),
            "{case}: the menu {menu:?} hangs just below the profile button {button:?}"
        );
        assert!(
            menu.left() < button.right() && menu.right() > button.left(),
            "{case}: the menu {menu:?} sits under the profile button {button:?}"
        );
    }
}
