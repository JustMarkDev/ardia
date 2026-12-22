use std::sync::Arc;

use ardia_state::groups::GroupColor;
use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, BookmarkId, GroupPatch};
use gpui::TestAppContext;

use super::support::{
    AnyWindow, Browser, InWindow, SteppedClock, active_profile as profile, bar_titles,
};
use crate::UiHost;
use crate::pages::bookmarks::edits;

fn show_bar(browser: &Browser, cx: &mut TestAppContext) {
    browser.patch(cx, SettingsPatch::new().set("bookmarksBar", "always"));
}

fn seed(browser: &Browser) -> BookmarkId {
    let profile = profile(browser);
    let store = browser.host.store();
    edits::add_url_to_bar(store, &profile, "Alpha", "https://alpha.example/").unwrap();
    edits::add_url_to_bar(store, &profile, "Beta", "https://beta.example/").unwrap();
    let folder = edits::add_folder_to_bar(store, &profile, "Work").unwrap();
    edits::add_url(
        store,
        &profile,
        &folder,
        None,
        "Inside",
        "https://inside.example/",
    )
    .unwrap();
    let other = store.snapshot().bookmarks_of(&profile).unwrap().other();
    edits::add_url(
        store,
        &profile,
        &other,
        None,
        "Elsewhere",
        "https://else.example/",
    )
    .unwrap();
    folder
}

fn right_click(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    let at = browser.drawn(cx, selector).center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    visual.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

#[gpui::test]
fn the_bar_context_menu_edits_the_clicked_bookmark_and_folder(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    seed(&browser);
    show_bar(&browser, cx);
    for (item, action, name) in [
        ("bookmarks-bar-item:Beta", "bookmark-menu:Edit…", "Second"),
        (
            "bookmarks-bar-item:Work",
            "bookmark-menu:Rename…",
            "Projects",
        ),
    ] {
        right_click(&browser, cx, item);
        browser.click(cx, action);
        assert!(browser.bounds(cx, "bookmarks-bar-menu").is_none());
        browser.keys(cx, "cmd-a");
        browser.typed(cx, name);
        browser.keys(cx, "enter");
    }
    assert_eq!(bar_titles(&browser), ["Alpha", "Second", "Projects"]);
}

#[gpui::test]
fn the_bar_context_menu_dismisses_and_opens_inside_folders(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    seed(&browser);
    show_bar(&browser, cx);
    right_click(&browser, cx, "bookmarks-bar");
    browser.drawn(cx, "bookmark-menu:New Folder…");
    browser.keys(cx, "escape");
    assert!(browser.bounds(cx, "bookmarks-bar-menu").is_none());

    browser.click(cx, "bookmarks-bar-item:Work");
    let _clock = super::support::SteppedClock::start();
    right_click(&browser, cx, "bookmark-folder-row:Inside");
    browser.click(cx, "bookmark-menu:Open in");
    browser.drawn(cx, "bookmark-menu:Incognito Window");
    browser.click(cx, "bookmark-menu:Edit…");
    browser.drawn(cx, "bookmark-dialog-title:Edit Bookmark");
}

#[gpui::test]
fn a_closing_subfolder_cannot_block_a_quick_click_on_edit(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let store = browser.host.store();
    let profile = profile(&browser);
    let mut folder = edits::add_folder_to_bar(store, &profile, "Work").unwrap();
    for title in ["Team", "Projects", "Links"] {
        folder = edits::add_folder(store, &profile, &folder, None, title).unwrap();
    }
    for i in 0..8 {
        edits::add_url(
            store,
            &profile,
            &folder,
            None,
            &format!("Link {i}"),
            &format!("https://example.com/{i}"),
        )
        .unwrap();
    }
    show_bar(&browser, cx);
    let _clock = super::support::SteppedClock::start();
    for item in [
        "bookmarks-bar-item:Work",
        "bookmark-folder-row:Team",
        "bookmark-folder-row:Projects",
        "bookmark-folder-row:Links",
    ] {
        browser.click(cx, item);
        crate::sidebar::motion_clock::advance(crate::primitives::tokens::duration::base());
        browser.redraw(cx);
    }
    let panel = browser.drawn(cx, "bookmark-folder-menu:3");
    right_click(&browser, cx, "bookmark-folder-row:Link 0");
    let edit = browser.drawn(cx, "bookmark-menu:Edit…").center();
    assert!(
        panel.contains(&edit),
        "Edit at {edit:?} must overlap {panel:?}"
    );
    browser.click_at(cx, edit);
    browser.drawn(cx, "bookmark-dialog-title:Edit Bookmark");
}

#[gpui::test]
fn the_bar_context_menu_can_hide_the_import_button(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let store = browser.host.store();
    let profile = profile(&browser);
    let folder = edits::add_folder_to_bar(store, &profile, "Work").unwrap();
    edits::remove_many(store, &profile, &[folder]).unwrap();
    show_bar(&browser, cx);
    right_click(&browser, cx, "bookmarks-bar-import");
    browser.click(cx, "bookmark-menu:Hide Import Bookmarks Button");
    assert!(browser.state().settings.bookmarks_import_dismissed);
}

#[gpui::test]
fn the_bar_context_menu_uses_the_native_choice_when_available(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    seed(&browser);
    show_bar(&browser, cx);
    browser.host.set_menu_pick(Some(Some("edit".into())));
    right_click(&browser, cx, "bookmarks-bar-item:Alpha");
    assert!(browser.bounds(cx, "bookmarks-bar-menu").is_none());
    browser.drawn(cx, "bookmark-dialog-title:Edit Bookmark");
}

#[gpui::test]
fn empty_bar_import_insets(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let store = browser.host.store();
    let profile = profile(&browser);
    let id = edits::add_folder_to_bar(store, &profile, "Temporary").unwrap();
    edits::remove_many(store, &profile, &[id]).unwrap();
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("addressBar", "sidebar")
            .set("pageFrame", 12),
    );
    show_bar(&browser, cx);
    let bar = browser.drawn(cx, "bookmarks-bar");
    let button = browser.drawn(cx, "bookmarks-bar-import");
    assert_eq!(button.left() - bar.left(), button.top() - bar.top());
    assert_eq!(button.top() - bar.top(), bar.bottom() - button.bottom());
}

#[gpui::test]
fn first_bookmark_has_matching_outer_insets(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    seed(&browser);
    show_bar(&browser, cx);
    for address in ["toolbar", "sidebar"] {
        browser.patch(cx, SettingsPatch::new().set("addressBar", address));
        let bar = browser.drawn(cx, "bookmarks-bar");
        let first = browser.drawn(cx, "bookmarks-bar-item:Alpha");
        assert_eq!(first.left() - bar.left(), first.top() - bar.top());
        assert_eq!(first.top() - bar.top(), bar.bottom() - first.bottom());
    }
}

#[gpui::test]
fn the_bar_shows_items_and_other_bookmarks_under_the_toolbar(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    assert!(browser.bounds(cx, "bookmarks-bar").is_none());
    seed(&browser);
    show_bar(&browser, cx);
    let bar = browser.drawn(cx, "bookmarks-bar");
    let toolbar = browser.drawn(cx, "toolbar");
    assert!(bar.top() >= toolbar.bottom() - gpui::px(1.));
    assert!(browser.bounds(cx, "bookmarks-bar-item:Alpha").is_some());
    assert!(browser.bounds(cx, "bookmarks-bar-item:Work").is_some());
}

#[gpui::test]
fn the_tinted_bookmarks_bar_rounds_only_exposed_card_corners(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    seed(&browser);
    show_bar(&browser, cx);
    let tint = ardia_theme::RgbaColor::hex(0x101820);
    browser.update_page(
        cx,
        &browser.active(),
        ardia_state::actions::PageUpdate {
            url: Some("https://alpha.example/".into()),
            theme_color: Some(Some(tint)),
            ..Default::default()
        },
    );
    for (tabs, address, exposed) in [
        ("sidebar", "sidebar", true),
        ("sidebar", "toolbar", false),
        ("top", "sidebar", false),
    ] {
        browser.patch(
            cx,
            SettingsPatch::new()
                .set("tabLayout", tabs)
                .set("addressBar", address)
                .set("pageFrame", 6),
        );
        browser.redraw(cx);
        let bar = browser.drawn(cx, "bookmarks-bar");
        let card = browser.drawn(cx, "content-card");
        assert_eq!(bar.top() == card.top(), exposed);
        let radius = browser.view(cx, |view| view.layout.unwrap().frame.radius);
        assert!(radius > 0.0);
        cx.in_window(browser.handle.into(), |_, window, _| {
            let scale = window.scale_factor();
            let bounds = bar.scale(scale);
            let scene = window.rendered_scene().flatten_groups();
            let fill = scene
                .quads
                .iter()
                .find(|quad| {
                    quad.bounds == bounds
                        && quad.content_mask.bounds.contains(&bounds.origin)
                        && quad.background.as_solid()
                            == Some(crate::primitives::theme_bridge::hsla(tint))
                })
                .expect("site tint covering the bookmarks bar");
            let corners = fill.corner_radii;
            let top = if exposed { radius * scale } else { 0.0 };
            assert_eq!(corners.top_left.0, top);
            assert_eq!(corners.top_right.0, top);
            assert_eq!(corners.bottom_left.0, 0.0);
            assert_eq!(corners.bottom_right.0, 0.0);
        });
    }
}

#[gpui::test]
fn folders_open_cascading_menus_with_open_all(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    seed(&browser);
    show_bar(&browser, cx);
    browser.click(cx, "bookmarks-bar-item:Work");
    assert!(browser.bounds(cx, "bookmark-folder-menu:0").is_some());
    assert!(browser.bounds(cx, "bookmark-folder-row:Inside").is_some());
    assert!(
        browser
            .bounds(cx, "bookmark-folder-action:Open All in New Tabs")
            .is_some()
    );
    let tabs = browser.tab_count();
    browser.click(cx, "bookmark-folder-action:Open All in New Tabs");
    assert_eq!(browser.tab_count(), tabs + 1);
    let closed = cx.update(|cx| {
        crate::bookmarks_bar::ui_for(&browser.window, cx)
            .read(cx)
            .panels
            .is_empty()
    });
    assert!(closed, "the menu starts closing");
}

#[gpui::test]
fn clicking_a_bar_bookmark_opens_it_in_the_tab(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    seed(&browser);
    show_bar(&browser, cx);
    let tab = browser.active();
    browser.click(cx, "bookmarks-bar-item:Alpha");
    assert_eq!(
        browser.state().tab(tab.as_str()).unwrap().url,
        "https://alpha.example/"
    );
}

#[gpui::test]
fn clicking_a_bar_bookmark_on_a_top_app_opens_a_new_tab_and_keeps_the_tile(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    seed(&browser);
    show_bar(&browser, cx);
    let tile = browser.new_tab(cx, "https://tile.example/");
    browser.pin_tabs(
        cx,
        vec![tile.clone()],
        Some(ardia_state::model::TabPin::TILE),
    );
    assert_eq!(browser.active(), tile, "the Top App is the active tab");
    let before = browser
        .state()
        .window(browser.window.as_str())
        .unwrap()
        .tab_ids
        .len();
    browser.click(cx, "bookmarks-bar-item:Alpha");
    let state = browser.state();
    assert_eq!(
        state.tab(tile.as_str()).unwrap().url,
        "https://tile.example/"
    );
    assert_eq!(
        state.window(browser.window.as_str()).unwrap().tab_ids.len(),
        before + 1
    );
    let opened = browser.active();
    assert_ne!(opened, tile);
    assert_eq!(
        state.tab(opened.as_str()).unwrap().url,
        "https://alpha.example/"
    );
    assert!(!state.in_pinned_container(opened.as_str()));
}

#[gpui::test]
fn dragging_on_the_bar_reorders(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    seed(&browser);
    show_bar(&browser, cx);
    let alpha = browser.bounds(cx, "bookmarks-bar-item:Alpha").unwrap();
    let work = browser.bounds(cx, "bookmarks-bar-item:Work").unwrap();
    let to = gpui::point(work.right() - gpui::px(2.), work.center().y);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(
        alpha.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    for step in 1..=8 {
        let t = step as f32 / 8.0;
        let at = gpui::point(
            alpha.center().x + (to.x - alpha.center().x) * t,
            alpha.center().y,
        );
        visual.simulate_mouse_move(at, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    }
    visual.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(bar_titles(&browser), ["Beta", "Work", "Alpha"]);
}

fn check_folder_menu_cover(cx: &mut TestAppContext, into_folder: bool) {
    use crate::bookmarks_bar::{Panel, fit};

    let browser = Browser::open(cx);
    let work = seed(&browser);
    let deeper = edits::add_folder(
        browser.host.store(),
        &profile(&browser),
        &work,
        None,
        "Deeper",
    )
    .unwrap();
    show_bar(&browser, cx);
    browser.click(cx, "bookmarks-bar-item:Work");
    let source = browser.bounds(cx, "bookmarks-bar-item:Alpha").unwrap();
    let ui = cx.update(|cx| crate::bookmarks_bar::ui_for(&browser.window, cx));
    let root = cx.update(|cx| ui.read(cx).panels[0].clone());
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(
        source.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.simulate_mouse_move(
        source.center() + gpui::point(gpui::px(12.), gpui::px(0.)),
        Some(gpui::MouseButton::Left),
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    cx.update(|cx| {
        ui.update(cx, |ui, cx| {
            ui.open_panel(root, true);
            cx.notify();
        })
    });
    browser.redraw(cx);
    let target = browser.bounds(cx, "bookmark-folder-row:Deeper").unwrap();
    let at = if into_folder {
        target.center()
    } else {
        gpui::point(target.center().x, target.top() + gpui::px(2.))
    };
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    visual.run_until_parked();
    browser.update(cx, |_, window, cx| window.simulate_next_frame(cx));
    browser.redraw(cx);
    assert!(cx.update(|cx| cx.has_active_drag()));
    let expected = if into_folder {
        fit::Spot::Into(deeper.clone())
    } else {
        fit::Spot::Slot {
            parent: work,
            slot: 1,
        }
    };
    assert_eq!(cx.update(|cx| ui.read(cx).spot.clone()), Some(expected));
    cx.update(|cx| {
        ui.update(cx, |ui, cx| {
            ui.open_panel(
                Panel {
                    key: deeper.to_string(),
                    parent: deeper.clone(),
                    from: 0,
                    anchor: fit::Rect {
                        x: crate::scale::points(at.x) - 100.,
                        y: crate::scale::points(at.y),
                        w: 0.,
                        h: 0.,
                    },
                    level: 1,
                },
                false,
            );
            cx.notify();
        })
    });
    browser.redraw(cx);
    browser.update(cx, |_, window, cx| window.simulate_next_frame(cx));
    browser.redraw(cx);
    assert!(
        browser
            .bounds(cx, "bookmark-folder-menu:1")
            .unwrap()
            .contains(&at)
    );
    assert!(
        cx.update(|cx| ui.read(cx).spot.is_none()),
        "an overlay arriving without a move clears the covered folder menu's {into_folder:?} drop"
    );
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_up(at, gpui::MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
}

fn check_bar_cover(cx: &mut TestAppContext, into_folder: bool, moves: bool) {
    let browser = Browser::open(cx);
    let work = seed(&browser);
    show_bar(&browser, cx);
    let source = browser.bounds(cx, "bookmarks-bar-item:Alpha").unwrap();
    let ui = cx.update(|cx| crate::bookmarks_bar::ui_for(&browser.window, cx));
    let target = browser.bounds(cx, "bookmarks-bar-item:Work").unwrap();
    let at = if into_folder {
        let lifted = source.size.width + crate::scale::px(crate::bookmarks_bar::fit::ITEM_GAP);
        gpui::point(target.center().x - lifted, target.center().y)
    } else {
        gpui::point(target.right() - gpui::px(2.), target.center().y)
    };
    let drag_to = |cx: &mut TestAppContext, at: gpui::Point<gpui::Pixels>| {
        let mut visual = browser.visual(cx);
        visual.simulate_mouse_move(at, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
        visual.run_until_parked();
    };
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(
        source.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    drag_to(
        cx,
        source.center() + gpui::point(gpui::px(12.), gpui::px(0.)),
    );
    drag_to(cx, at);
    browser.redraw(cx);
    browser.update(cx, |_, window, cx| window.simulate_next_frame(cx));
    browser.redraw(cx);
    assert!(cx.update(|cx| cx.has_active_drag()));
    let aimed = cx.update(|cx| ui.read(cx).spot.clone());
    assert_eq!(
        matches!(&aimed, Some(crate::bookmarks_bar::fit::Spot::Into(id)) if *id == work),
        into_folder,
        "the drag aims at the bar before the overlay arrives: {aimed:?}"
    );
    assert!(aimed.is_some());
    browser.update(cx, |view, window, cx| {
        view.handle(
            crate::msg::Msg::Menu(Some((
                crate::msg::MenuTarget::App,
                at - gpui::point(gpui::px(20.), gpui::px(10.)),
            ))),
            window,
            cx,
        )
    });
    browser.redraw(cx);
    assert!(
        browser
            .bounds(cx, "context-menu")
            .expect("the overlay is drawn")
            .contains(&at)
    );
    if moves {
        drag_to(cx, at + gpui::point(gpui::px(1.), gpui::px(0.)));
    } else {
        browser.update(cx, |_, window, cx| window.simulate_next_frame(cx));
    }
    browser.redraw(cx);
    assert_eq!(
        cx.update(|cx| ui.read(cx).spot.clone()),
        None,
        "a drag over an overlay aims at nothing on the bar under it"
    );
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_up(at, gpui::MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
}

#[gpui::test]
fn a_drop_aimed_in_the_overflow_menu_outlives_the_bars_own_check(cx: &mut TestAppContext) {
    use crate::bookmarks_bar::Panel;
    use crate::bookmarks_bar::fit::{Rect, Spot};

    let browser = Browser::open(cx);
    seed(&browser);
    let profile = profile(&browser);
    for index in 0..40 {
        edits::add_url_to_bar(
            browser.host.store(),
            &profile,
            &format!("Bookmark {index}"),
            &format!("https://site{index}.example/"),
        )
        .unwrap();
    }
    show_bar(&browser, cx);
    let source = browser.bounds(cx, "bookmarks-bar-item:Alpha").unwrap();
    let ui = cx.update(|cx| crate::bookmarks_bar::ui_for(&browser.window, cx));
    let root = browser
        .host
        .store()
        .snapshot()
        .bookmarks_of(&profile)
        .unwrap()
        .bar();
    let bar = browser.bounds(cx, "bookmarks-bar").unwrap();
    let overflow = Panel {
        key: crate::bookmarks_bar::panel_key(&root, 20),
        parent: root,
        from: 20,
        anchor: Rect {
            x: crate::scale::points(bar.center().x),
            y: crate::scale::points(bar.top()),
            w: 0.,
            h: crate::scale::points(bar.size.height),
        },
        level: 0,
    };
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(
        source.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.simulate_mouse_move(
        source.center() + gpui::point(gpui::px(12.), gpui::px(0.)),
        Some(gpui::MouseButton::Left),
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    cx.update(|cx| {
        ui.update(cx, |ui, cx| {
            ui.open_panel(overflow, true);
            cx.notify();
        })
    });
    browser.redraw(cx);
    let menu = browser.bounds(cx, "bookmark-folder-menu:0").unwrap();
    let at = gpui::point(menu.center().x, menu.top() + gpui::px(40.));
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    visual.run_until_parked();
    let aimed = cx.update(|cx| ui.read(cx).spot.clone());
    assert!(
        matches!(&aimed, Some(Spot::Slot { .. } | Spot::Into(_))),
        "the drag aims inside the overflow menu"
    );
    browser.redraw(cx);
    browser.update(cx, |_, window, cx| window.simulate_next_frame(cx));
    browser.redraw(cx);
    assert_eq!(cx.update(|cx| ui.read(cx).spot.clone()), aimed);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_up(at, gpui::MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
}

#[gpui::test]
fn bar_slot_clears_when_a_menu_covers_a_still_pointer(cx: &mut TestAppContext) {
    check_bar_cover(cx, false, false);
}

#[gpui::test]
fn bar_ring_clears_when_a_menu_covers_a_still_pointer(cx: &mut TestAppContext) {
    check_bar_cover(cx, true, false);
}

#[gpui::test]
fn bar_shows_no_marker_for_a_drag_that_moves_over_a_menu(cx: &mut TestAppContext) {
    check_bar_cover(cx, false, true);
}

#[gpui::test]
fn folder_menu_slot_clears_when_a_menu_covers_a_still_pointer(cx: &mut TestAppContext) {
    check_folder_menu_cover(cx, false);
}

#[gpui::test]
fn folder_menu_ring_clears_when_a_menu_covers_a_still_pointer(cx: &mut TestAppContext) {
    check_folder_menu_cover(cx, true);
}

#[gpui::test]
fn bookmark_page_shows_the_added_dialog(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.update(cx, |view, window, cx| {
        view.run_command("bookmarkPage", window, cx)
    });
    cx.run_until_parked();
    assert!(browser.bounds(cx, "bookmark-dialog").is_some());
    assert!(browser.bounds(cx, "bookmark-folder-picker").is_some());
    assert_eq!(bar_titles(&browser).len(), 1);
    browser.click(cx, "bookmark-dialog-button:Remove");
    assert!(browser.bounds(cx, "bookmark-dialog").is_none());
    assert!(bar_titles(&browser).is_empty());
}

#[gpui::test]
fn the_toolbar_star_opens_the_bookmark_dialog_to_add_and_to_edit(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    for (key, value) in [
        ("addressBar", "toolbar"),
        ("addressBarButtons", "always"),
        ("addressBarAction", "bookmark"),
    ] {
        browser.patch(cx, SettingsPatch::new().set(key, value));
    }
    browser.new_tab(cx, SOLO);
    browser.redraw(cx);
    let star_label = |title: &str| {
        crate::content::find_bar::with_shortcut(
            title,
            crate::keybindings::hint(&browser.state(), "bookmarkPage"),
        )
        .to_string()
    };
    assert!(browser.bounds(cx, "url-bookmark").is_some());
    assert!(spoken_buttons(&browser, cx).contains(&star_label("Bookmark This Page")));

    browser.click(cx, "url-bookmark");
    browser.redraw(cx);
    assert!(
        browser
            .bounds(cx, "bookmark-dialog-title:Bookmark Added")
            .is_some(),
        "the star opens the Bookmark Added dialog"
    );
    let added = bar_node(&browser, SOLO);
    browser.click(cx, "bookmark-dialog-button:Done");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "bookmark-dialog").is_none());
    assert!(spoken_buttons(&browser, cx).contains(&star_label("Edit Bookmark")));

    browser.click(cx, "url-bookmark");
    browser.redraw(cx);
    assert!(
        browser
            .bounds(cx, "bookmark-dialog-title:Edit Bookmark")
            .is_some(),
        "the star on a bookmarked page opens the Edit Bookmark dialog"
    );
    assert!(
        browser
            .bounds(cx, "bookmark-dialog-button:Remove")
            .is_some()
    );
    assert_eq!(
        bar_node(&browser, SOLO).id(),
        added.id(),
        "clicking the star again keeps the bookmark"
    );
    assert_eq!(bar_titles(&browser).len(), 1);
}

fn star_pane_left_of_middle(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.redraw(cx);
    let split = browser.drawn(cx, "split-view");
    let star = browser.drawn(cx, "url-bookmark");
    star.center().x < split.center().x
}

#[gpui::test]
fn the_star_on_an_inactive_split_pane_bookmarks_that_pane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    const LEFT: &str = "https://left.example/";
    const RIGHT: &str = "https://right.example/";
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("addressBarButtons", "always")
            .set("addressBarAction", "bookmark"),
    );
    let left = browser.new_tab(cx, LEFT);
    let right = browser.new_tab(cx, RIGHT);
    browser.split_tabs(
        cx,
        vec![left.clone(), right.clone()],
        ardia_state::model::Orientation::Horizontal,
    );
    browser.settle_split_motion(cx);
    let window: gpui::AnyWindowHandle = browser.handle.into();
    let stars = window.with_view(cx, |_, window, _| window.debug_bounds_count("url-bookmark"));
    assert_eq!(stars, 2, "each split pane shows its own star");

    browser.activate_tab(cx, &left);
    let (clicked, url, other, other_url) = if star_pane_left_of_middle(&browser, cx) {
        browser.activate_tab(cx, &right);
        (left, LEFT, right, RIGHT)
    } else {
        (right, RIGHT, left, LEFT)
    };
    assert_eq!(
        star_pane_left_of_middle(&browser, cx),
        url == LEFT,
        "the star under test stays on the inactive pane"
    );
    assert_eq!(browser.active(), other);

    browser.click(cx, "url-bookmark");
    browser.redraw(cx);
    assert!(
        browser
            .bounds(cx, "bookmark-dialog-title:Bookmark Added")
            .is_some()
    );
    assert_eq!(browser.active(), clicked, "the clicked pane becomes active");
    let state = browser.state();
    let tree = state.bookmarks_of(&profile(&browser)).unwrap();
    assert!(
        tree.find_url(url).is_some(),
        "the clicked pane's page is saved"
    );
    assert!(
        tree.find_url(other_url).is_none(),
        "the other pane's page is not saved"
    );
}

fn split_two(
    cx: &mut TestAppContext,
    orientation: ardia_state::model::Orientation,
    settings: SettingsPatch,
) -> (Browser, [ardia_state::TabId; 2]) {
    let browser = Browser::open(cx);
    browser.patch(cx, settings);
    let first = browser.new_tab(cx, "https://first.example/");
    let second = browser.new_tab(cx, "https://second.example/");
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![first.clone(), second.clone()],
            orientation,
        },
    );
    browser.settle_split_motion(cx);
    (browser, [first, second])
}

fn toolbar_star() -> SettingsPatch {
    SettingsPatch::new()
        .set("addressBar", "toolbar")
        .set("addressBarButtons", "always")
        .set("addressBarAction", "bookmark")
}

fn run_layer_command(
    browser: &Browser,
    cx: &mut TestAppContext,
    command: &'static str,
    case: &str,
) -> gpui::Bounds<gpui::Pixels> {
    browser.update(cx, |view, window, cx| view.run_command(command, window, cx));
    cx.run_until_parked();
    browser.redraw(cx);
    browser
        .bounds(cx, "bookmark-dialog")
        .unwrap_or_else(|| panic!("{case}: {command} opened no dialog"))
}

fn window_size(browser: &Browser, cx: &mut TestAppContext) -> gpui::Size<gpui::Pixels> {
    browser.update(cx, |_, window, _| window.bounds().size)
}

fn assert_dialog_inside_window(
    browser: &Browser,
    cx: &mut TestAppContext,
    dialog: gpui::Bounds<gpui::Pixels>,
    case: &str,
) {
    let window = window_size(browser, cx);
    assert!(
        dialog.left() >= gpui::px(0.)
            && dialog.top() >= gpui::px(0.)
            && dialog.right() <= window.width
            && dialog.bottom() <= window.height,
        "{case}: the dialog at {dialog:?} leaves the window {window:?}"
    );
}

fn close_dialog(browser: &Browser, cx: &mut TestAppContext) {
    browser.click(cx, "bookmark-dialog-button:Remove");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "bookmark-dialog").is_none());
}

fn bookmark_from_each_pane(cx: &mut TestAppContext, orientation: ardia_state::model::Orientation) {
    use crate::bookmarks_bar::dialog::RIGHT_INSET;
    let _clock = SteppedClock::start();
    let (browser, tabs) = split_two(cx, orientation, toolbar_star());
    let split = browser.drawn(cx, "split-view");
    let mut rings = Vec::new();
    for (tab, case) in tabs.into_iter().zip(["first pane", "second pane"]) {
        let case = format!("{orientation:?} split, {case}");
        browser.act(cx, Action::ActivateTab { tab });
        browser.redraw(cx);
        let ring = browser
            .bounds(cx, "split-focus-ring")
            .unwrap_or_else(|| panic!("{case}: the active pane's focus ring"));
        let dialog = run_layer_command(&browser, cx, "bookmarkPage", &case);
        let inset = ring.right() - dialog.right();
        assert!(
            inset >= gpui::px(0.) && inset <= gpui::px(RIGHT_INSET + 8.),
            "{case}: the dialog at {dialog:?} does not hang from the right of the active pane {ring:?}"
        );
        let drop = dialog.top() - ring.top();
        assert!(
            drop > gpui::px(0.) && drop < gpui::px(96.),
            "{case}: the dialog at {dialog:?} does not hang from the active pane's toolbar {ring:?}"
        );
        assert_dialog_inside_window(&browser, cx, dialog, &case);
        close_dialog(&browser, cx);
        rings.push(ring);
    }
    assert!(
        rings[0].right() < split.right() - gpui::px(1.)
            || rings[1].top() > split.top() + gpui::px(1.),
        "{orientation:?} split: the panes {rings:?} do not divide the split {split:?}"
    );
}

#[gpui::test]
fn the_bookmark_dialog_hangs_from_the_active_side_by_side_pane(cx: &mut TestAppContext) {
    bookmark_from_each_pane(cx, ardia_state::model::Orientation::Horizontal);
}

#[gpui::test]
fn the_bookmark_dialog_hangs_from_the_active_stacked_pane(cx: &mut TestAppContext) {
    bookmark_from_each_pane(cx, ardia_state::model::Orientation::Vertical);
}

#[gpui::test]
fn bookmark_all_tabs_stays_at_the_window_corner_from_a_lower_split_pane(cx: &mut TestAppContext) {
    use crate::bookmarks_bar::dialog::RIGHT_INSET;
    let case = "Bookmark All Tabs from the lower pane";
    let _clock = SteppedClock::start();
    let (browser, [_, lower]) = split_two(
        cx,
        ardia_state::model::Orientation::Vertical,
        toolbar_star(),
    );
    seed(&browser);
    let split = browser.drawn(cx, "split-view");
    browser.activate_tab(cx, &lower);
    browser.redraw(cx);
    let ring = browser.drawn(cx, "split-focus-ring");
    assert!(
        ring.top() > split.top() + gpui::px(1.),
        "{case}: the lower pane is active"
    );
    let dialog = run_layer_command(&browser, cx, "bookmarkAllTabs", case);
    let inset = split.right() - dialog.right();
    assert!(
        inset >= gpui::px(0.) && inset <= gpui::px(RIGHT_INSET + 8.),
        "{case}: the dialog at {dialog:?} does not hang from the card's right edge {split:?}"
    );
    assert!(
        dialog.top() <= split.top() && dialog.top() < ring.top(),
        "{case}: the dialog at {dialog:?} left the window toolbar for the lower pane {ring:?}"
    );
    assert_dialog_inside_window(&browser, cx, dialog, case);
}

#[gpui::test]
fn a_narrow_split_window_without_a_sidebar_keeps_the_dialog_on_screen(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tabs) = split_two(
        cx,
        ardia_state::model::Orientation::Horizontal,
        toolbar_star(),
    );
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::command("toggleSidebar"), window, cx);
        view.snap_dock(0.0);
    });
    let visual = browser.visual(cx);
    visual.simulate_resize(gpui::size(gpui::px(500.0), gpui::px(640.0)));
    visual.run_until_parked();
    browser.redraw(cx);
    assert_eq!(window_size(&browser, cx).width, gpui::px(500.0));
    for (tab, case) in tabs
        .into_iter()
        .zip(["narrow left pane", "narrow right pane"])
    {
        browser.act(cx, Action::ActivateTab { tab });
        browser.redraw(cx);
        let ring = browser
            .bounds(cx, "split-focus-ring")
            .unwrap_or_else(|| panic!("{case}: the active pane's focus ring"));
        assert!(
            ring.size.width < gpui::px(crate::bookmarks_bar::dialog::ADDED_WIDTH),
            "{case}: the pane {ring:?} is narrower than the dialog"
        );
        let dialog = run_layer_command(&browser, cx, "bookmarkPage", case);
        assert_dialog_inside_window(&browser, cx, dialog, case);
        assert!(
            dialog.top() > ring.top(),
            "{case}: the dialog at {dialog:?} rose above the pane {ring:?}"
        );
        close_dialog(&browser, cx);
    }
}

fn bookmark_each_stacked_pane(
    cx: &mut TestAppContext,
    settings: SettingsPatch,
    label: &str,
) -> (
    Browser,
    Vec<(ardia_state::TabId, gpui::Bounds<gpui::Pixels>)>,
) {
    let (browser, tabs) = split_two(cx, ardia_state::model::Orientation::Vertical, settings);
    let mut placed = Vec::new();
    for (tab, pane) in tabs.into_iter().zip(["top pane", "bottom pane"]) {
        let case = format!("{label}, {pane}");
        browser.activate_tab(cx, &tab);
        browser.redraw(cx);
        let dialog = run_layer_command(&browser, cx, "bookmarkPage", &case);
        assert_dialog_inside_window(&browser, cx, dialog, &case);
        close_dialog(&browser, cx);
        placed.push((tab, dialog));
    }
    (browser, placed)
}

fn card_pane(
    browser: &Browser,
    cx: &mut TestAppContext,
    tab: &ardia_state::TabId,
) -> (
    crate::window::layout::ChromeLayout,
    crate::window::layout::Rect,
) {
    let layout = browser.view(cx, |view| view.layout.expect("a laid out window"));
    let state = browser.state();
    let split = state.split_of(tab.as_str()).expect("the split");
    let page = layout.page();
    let rect =
        crate::content::split_view::pane_rects(split, page.w, page.h, layout.frame.split_gap)
            .into_iter()
            .find(|(id, _)| id == tab)
            .map(|(_, rect)| rect)
            .expect("the pane");
    (layout, rect)
}

#[gpui::test]
fn minimalism_split_panes_hang_the_dialog_from_their_own_top_with_no_toolbar(
    cx: &mut TestAppContext,
) {
    use crate::bookmarks_bar::dialog::{BELOW_TOOLBAR, RIGHT_INSET};
    use crate::scale::points;
    let _clock = SteppedClock::start();
    let (browser, placed) = bookmark_each_stacked_pane(
        cx,
        SettingsPatch::new().set("minimalismMode", true),
        "minimalism",
    );
    assert!(browser.state().settings.minimalism_mode, "minimalism is on");
    assert!(
        browser.bounds(cx, "url-bookmark").is_none(),
        "minimalism shows no toolbar star"
    );
    let (bottom_tab, dialog) = &placed[1];
    let (layout, rect) = card_pane(&browser, cx, bottom_tab);
    assert_eq!(layout.toolbar, 0.0, "minimalism leaves no toolbar row");
    assert!(rect.y > 0.5, "the second pane sits below the first");
    let want_top = layout.card.y + rect.y - BELOW_TOOLBAR;
    let want_right = layout.card.x + rect.right() - RIGHT_INSET;
    assert!(
        (points(dialog.top()) - want_top).abs() < 1.0,
        "minimalism, bottom pane: the dialog at {dialog:?} is not at the pane's top {want_top}"
    );
    assert!(
        (points(dialog.right()) - want_right).abs() < 1.0,
        "minimalism, bottom pane: the dialog at {dialog:?} is not at the pane's right {want_right}"
    );
    assert!(
        points(placed[0].1.top()) < want_top,
        "minimalism: the top pane's dialog stays above the bottom pane's"
    );
}

#[gpui::test]
fn a_sidebar_field_split_hangs_the_dialog_under_the_field_for_every_pane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, placed) = bookmark_each_stacked_pane(
        cx,
        SettingsPatch::new()
            .set("addressBar", "sidebar")
            .set("addressBarAction", "bookmark"),
        "address field in the sidebar",
    );
    let field = browser.drawn(cx, "arc-address");
    for (tab, dialog) in &placed {
        let below = dialog.top() - field.bottom();
        assert!(
            below >= gpui::px(0.)
                && below <= gpui::px(crate::bookmarks_bar::dialog::BELOW_FIELD + 1.),
            "{tab:?}: the dialog at {dialog:?} does not hang under the field at {field:?}"
        );
        assert!(
            (dialog.left() - field.left()).abs() <= gpui::px(4.),
            "{tab:?}: the dialog at {dialog:?} is not lined up with the field at {field:?}"
        );
    }
}

fn point_at(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    let at = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, gpui::Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

fn star_opens_the_dialog_under_the_field(
    browser: &Browser,
    cx: &mut TestAppContext,
    case: &str,
) -> gpui::Bounds<gpui::Pixels> {
    point_at(browser, cx, "arc-address-actions");
    browser.click(cx, "field-bookmark");
    browser.redraw(cx);
    let field = browser
        .bounds(cx, "arc-address")
        .unwrap_or_else(|| panic!("{case}: the field"));
    let dialog = browser
        .bounds(cx, "bookmark-dialog")
        .unwrap_or_else(|| panic!("{case}: the star opened no dialog"));
    let below = dialog.top() - field.bottom();
    assert!(
        below >= gpui::px(0.) && below <= gpui::px(crate::bookmarks_bar::dialog::BELOW_FIELD + 1.),
        "{case}: the dialog at {dialog:?} does not hang under the field at {field:?}"
    );
    assert!(
        (dialog.left() - field.left()).abs() <= gpui::px(4.),
        "{case}: the dialog at {dialog:?} is not lined up with the field at {field:?}"
    );
    dialog
}

#[gpui::test]
fn the_address_bar_action_picks_the_sidebar_fields_page_button(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("addressBar", "sidebar")
            .set("addressBarButtons", "always"),
    );
    let _tab = browser.new_tab(cx, "https://example.com");
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "field-copy").is_some(),
        "the default action is Copy Link"
    );
    assert!(browser.bounds(cx, "field-bookmark").is_none());
    browser.patch(cx, SettingsPatch::new().set("addressBarAction", "bookmark"));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "field-bookmark").is_some());
    assert!(browser.bounds(cx, "field-copy").is_none());
}

#[gpui::test]
fn the_sidebar_fields_find_searches_the_visible_peek(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("addressBar", "sidebar")
            .set("addressBarButtons", "always")
            .set("addressBarAction", "findOnPage"),
    );
    let tab = browser.new_tab(cx, "file:///field.html");
    browser.open_peek(cx, "https://peeked.example/", Some(tab.clone()));
    browser.open_peek_fully(cx);
    let state = browser.state();
    let peek_tab = state
        .shown_peek(browser.window.as_str())
        .expect("peek")
        .tab_id
        .clone();
    assert!(browser.bounds(cx, "field-find").is_some());
    browser.click(cx, "field-find");
    browser.redraw(cx);
    let find_of = |id: &ardia_state::TabId| {
        browser
            .state()
            .tab(id.as_str())
            .expect("tab")
            .live
            .find
            .clone()
    };
    assert!(
        find_of(&peek_tab).open,
        "Find opens on the shown peek, like ⌘F"
    );
    browser.typed(cx, "needle");
    assert_eq!(find_of(&peek_tab).query, "needle");
    assert!(!find_of(&tab).open, "the covered page stays unfound");
}

#[gpui::test]
fn the_dialog_hangs_under_the_sidebar_field_docked_and_floating(cx: &mut TestAppContext) {
    use crate::sidebar::motion_clock;
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("addressBar", "sidebar")
            .set("addressBarAction", "bookmark"),
    );
    browser.redraw(cx);
    star_opens_the_dialog_under_the_field(&browser, cx, "docked");
    browser.click(cx, "bookmark-dialog-button:Remove");
    assert!(browser.bounds(cx, "bookmark-dialog").is_none());

    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::EdgeHover(true), window, cx);
        view.peek.snap(1.0);
    });
    browser.redraw(cx);
    assert!(browser.bounds(cx, "peek-sidebar").is_some());
    let opened = star_opens_the_dialog_under_the_field(&browser, cx, "floating");

    motion_clock::step_by_hand();
    point_at(&browser, cx, "bookmark-dialog-button:Done");
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::EdgeHover(false), window, cx);
    });
    let step = std::time::Duration::from_millis(20);
    for _ in 0..25 {
        motion_clock::advance(step);
        cx.executor().advance_clock(step);
        browser.redraw(cx);
        if browser.bounds(cx, "peek-sidebar").is_none() {
            continue;
        }
        assert_eq!(
            browser.bounds(cx, "bookmark-dialog"),
            Some(opened),
            "the dialog moved while the floating sidebar left"
        );
    }
    let gone = browser.bounds(cx, "peek-sidebar").is_none();
    motion_clock::run_freely();
    assert!(gone, "the floating sidebar never left");
}

#[gpui::test]
fn add_to_sidebar_keeps_subfolders_as_nested_pinned_groups(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = profile(&browser);
    let store = browser.host.store();
    let top = edits::add_folder_to_bar(store, &profile, "Trip").unwrap();
    edits::add_url(store, &profile, &top, None, "Map", "https://map.example/").unwrap();
    let inner = edits::add_folder(store, &profile, &top, None, "Hotels").unwrap();
    edits::add_url(store, &profile, &inner, None, "Inn", "https://inn.example/").unwrap();
    edits::add_url(
        store,
        &profile,
        &inner,
        None,
        "Lodge",
        "https://lodge.example/",
    )
    .unwrap();
    let host: Arc<dyn UiHost> = browser.host.clone();
    let made = crate::bookmarks_bar::groups::add_folder_groups(
        &host,
        Some(&browser.window),
        &profile,
        std::slice::from_ref(&top),
        false,
    );
    cx.run_until_parked();
    let state = browser.state();
    assert_eq!(made.groups.len(), 1);
    let outer = state.groups.get(&made.groups[0]).unwrap();
    assert_eq!(outer.name, "Trip");
    assert!(outer.pinned);
    assert_eq!(outer.tab_ids.len(), 3);
    let inner = state
        .groups
        .values()
        .find(|g| g.parent_id.as_ref() == Some(&outer.id))
        .expect("Hotels nests inside Trip");
    assert_eq!(inner.name, "Hotels");
    assert!(inner.pinned);
    assert_eq!(inner.tab_ids.len(), 2);
}

#[gpui::test]
fn a_folder_group_opens_every_screen_of_one_web_app_once(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = profile(&browser);
    let top_app = browser.new_tab(cx, "https://app.example/#/a");
    browser.pin_tabs(cx, vec![top_app], Some(TabPin::TILE));
    let store = browser.host.store();
    let folder = edits::add_folder_to_bar(store, &profile, "Mail").unwrap();
    for (title, url) in [
        ("Inbox", "https://mail.example/mail/u/0/#inbox"),
        ("Sent", "https://mail.example/mail/u/0/#sent"),
        ("Inbox again", "https://mail.example/mail/u/0#inbox"),
        ("Docs", "https://docs.example/x"),
        ("Docs slash", "https://docs.example/x/"),
        ("Docs empty", "https://docs.example/x#"),
        ("App A", "https://app.example/#/a"),
        ("App B", "https://app.example/#/b"),
    ] {
        edits::add_url(store, &profile, &folder, None, title, url).unwrap();
    }
    let host: Arc<dyn UiHost> = browser.host.clone();
    let made = crate::bookmarks_bar::groups::add_folder_groups(
        &host,
        Some(&browser.window),
        &profile,
        std::slice::from_ref(&folder),
        false,
    );
    cx.run_until_parked();
    let state = browser.state();
    assert_eq!(made.groups.len(), 1);
    let urls: Vec<&str> = state
        .groups
        .get(&made.groups[0])
        .unwrap()
        .tab_ids
        .iter()
        .filter_map(|id| state.tabs.get(id))
        .map(|tab| tab.url.as_str())
        .collect();
    assert_eq!(
        urls,
        [
            "https://mail.example/mail/u/0/#inbox",
            "https://mail.example/mail/u/0/#sent",
            "https://docs.example/x",
            "https://app.example/#/b",
        ]
    );
}

#[gpui::test]
fn a_group_sent_to_the_bar_comes_back_with_its_icons_and_color(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = profile(&browser);
    let a = browser.new_tab(cx, "https://a.example/");
    let b = browser.new_tab(cx, "https://b.example/");
    let named = |name: &str| {
        browser
            .state()
            .groups
            .values()
            .find(|g| g.name == name)
            .map(|g| g.id.clone())
            .expect("the group")
    };
    browser.group_tabs(cx, vec![a, b.clone()], "Outer", false);
    let outer = named("Outer");
    browser.group_tabs(cx, vec![b], "Nested", false);
    let nested = named("Nested");
    assert_eq!(
        browser
            .state()
            .groups
            .get(&nested)
            .unwrap()
            .parent_id
            .as_ref(),
        Some(&outer)
    );
    for (group, icon, color) in [
        (&outer, "symbol:star.fill", Some(GroupColor::Blue)),
        (&nested, "symbol:book", Some(GroupColor::NoColor)),
    ] {
        browser.update_group(
            cx,
            group,
            GroupPatch {
                icon: Some(Some(icon.into())),
                color: Some(color),
                ..GroupPatch::default()
            },
        );
    }
    browser.update(cx, |view, window, cx| {
        view.group_to_bookmarks_bar(outer.clone(), window, cx)
    });
    cx.run_until_parked();
    let converted = browser.state();
    assert!(!converted.groups.contains_key(&outer));
    assert!(!converted.groups.contains_key(&nested));
    let folder = {
        let state = browser.state();
        let tree = state.bookmarks_of(&profile).unwrap();
        tree.children(tree.bar().as_str())
            .iter()
            .find(|id| tree.get(id.as_str()).is_some_and(|n| n.title() == "Outer"))
            .cloned()
            .expect("Outer is on the bar")
    };
    let host: Arc<dyn UiHost> = browser.host.clone();
    crate::bookmarks_bar::add_folder_to_sidebar(&host, &folder, &browser.window, &profile);
    cx.run_until_parked();
    let state = browser.state();
    let restored = |name: &str| {
        state
            .groups
            .values()
            .find(|g| g.name == name)
            .expect("restored")
    };
    let outer = restored("Outer");
    let nested = restored("Nested");
    assert_eq!(nested.parent_id.as_ref(), Some(&outer.id));
    assert_eq!(
        (outer.icon.as_deref(), outer.color),
        (Some("symbol:star.fill"), Some(GroupColor::Blue))
    );
    assert_eq!(
        (nested.icon.as_deref(), nested.color),
        (Some("symbol:book"), Some(GroupColor::NoColor))
    );
}

#[test]
fn export_toasts_reveal_the_written_file() {
    let command = format!(
        "{}{}",
        crate::popovers::toast::REVEAL_ACTION,
        "/tmp/Ardia Bookmarks.html"
    );
    assert_eq!(
        crate::popovers::toast::reveal_target(&command),
        Some("/tmp/Ardia Bookmarks.html")
    );
    assert_eq!(crate::popovers::toast::reveal_target("reveal:"), None);
    assert_eq!(crate::popovers::toast::reveal_target("undoClearTabs"), None);
}

#[gpui::test]
fn new_folder_asks_in_the_window_and_files_the_folder(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = profile(&browser);
    show_bar(&browser, cx);
    seed(&browser);
    let bar = browser
        .state()
        .bookmarks_of(&profile)
        .map(|tree| tree.bar())
        .unwrap();
    browser.update(cx, |view, window, cx| {
        let ctx = crate::bookmarks_bar::BarCtx::for_window(
            &view.host,
            &view.emit,
            &view.window_id,
            &view.look.p,
            false,
            cx,
        )
        .unwrap();
        crate::bookmarks_bar::dialog::prompt_new_folder(&ctx, bar.clone(), None, None, cx);
        let _ = window;
    });
    browser.redraw(cx);
    assert!(browser.bounds(cx, "bookmark-prompt").is_some());
    browser.typed(cx, "Reading");
    browser.keys(cx, "enter");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "bookmark-prompt").is_none());
    assert!(bar_titles(&browser).contains(&"Reading".to_owned()));
}

fn editor_name(browser: &Browser, cx: &mut TestAppContext) -> Option<String> {
    browser.update(cx, |view, _, cx| {
        let ctx = crate::bookmarks_bar::BarCtx::for_window(
            &view.host,
            &view.emit,
            &view.window_id,
            &view.look.p,
            false,
            cx,
        )?;
        match ctx.ui.read(cx).dialog.as_ref()? {
            crate::bookmarks_bar::dialog::Dialog::Editor { fields, .. } => {
                Some(fields.name.read(cx).text().to_string())
            }
            _ => None,
        }
    })
}

#[gpui::test]
fn closing_the_new_folder_prompt_gives_the_keyboard_back_to_the_open_editor(
    cx: &mut TestAppContext,
) {
    for close in ["escape", "enter"] {
        let browser = Browser::open(cx);
        let profile = profile(&browser);
        show_bar(&browser, cx);
        seed(&browser);
        let bar = browser
            .state()
            .bookmarks_of(&profile)
            .map(|tree| tree.bar())
            .unwrap();
        browser.update(cx, |view, window, cx| {
            let ctx = crate::bookmarks_bar::BarCtx::for_window(
                &view.host,
                &view.emit,
                &view.window_id,
                &view.look.p,
                false,
                cx,
            )
            .unwrap();
            crate::bookmarks_bar::dialog::open_editor(
                &ctx,
                None,
                false,
                Some(bar.clone()),
                None,
                window,
                cx,
            );
        });
        browser.redraw(cx);
        browser.update(cx, |view, _, cx| {
            let ctx = crate::bookmarks_bar::BarCtx::for_window(
                &view.host,
                &view.emit,
                &view.window_id,
                &view.look.p,
                false,
                cx,
            )
            .unwrap();
            crate::bookmarks_bar::dialog::prompt_new_folder(&ctx, bar.clone(), None, Some(()), cx);
        });
        browser.redraw(cx);
        assert!(browser.bounds(cx, "bookmark-prompt").is_some(), "{close}");
        browser.typed(cx, "Reading");
        browser.keys(cx, close);
        browser.redraw(cx);
        assert!(browser.bounds(cx, "bookmark-prompt").is_none(), "{close}");
        assert!(browser.bounds(cx, "bookmark-dialog").is_some(), "{close}");
        browser.typed(cx, "Typed");
        browser.redraw(cx);
        assert_eq!(
            editor_name(&browser, cx).as_deref(),
            Some("Typed"),
            "{close}: typing after the prompt closed missed the editor's name field"
        );
    }
}

#[gpui::test]
fn links_dropped_on_the_bar_become_bookmarks_at_the_spot(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    show_bar(&browser, cx);
    seed(&browser);
    let profile = profile(&browser);
    let bar = browser
        .state()
        .bookmarks_of(&profile)
        .map(|tree| tree.bar())
        .unwrap();
    browser.update(cx, |view, _, cx| {
        let ctx = crate::bookmarks_bar::BarCtx::for_window(
            &view.host,
            &view.emit,
            &view.window_id,
            &view.look.p,
            false,
            cx,
        )
        .unwrap();
        crate::bookmarks_bar::set_spot(
            &ctx,
            Some(crate::bookmarks_bar::fit::Spot::Slot {
                parent: bar.clone(),
                slot: 1,
            }),
            None,
            0,
            cx,
        );
        let items = gpui::ExternalItems {
            paths: Vec::new(),
            urls: vec![
                "https://dropped.example/a".to_owned(),
                "javascript:alert(1)".to_owned(),
            ],
            text: Some("Dropped Page".to_owned()),
        };
        crate::bookmarks_bar::drop_links(&ctx, &items, cx);
    });
    assert_eq!(
        bar_titles(&browser),
        ["Alpha", "Dropped Page", "Beta", "Work"]
    );
}

#[gpui::test]
fn a_pending_hover_never_reopens_a_submenu_after_the_menu_closes(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let work = seed(&browser);
    edits::add_folder(
        browser.host.store(),
        &profile(&browser),
        &work,
        None,
        "Deeper",
    )
    .unwrap();
    show_bar(&browser, cx);
    browser.click(cx, "bookmarks-bar-item:Work");
    let deeper = browser.drawn(cx, "bookmark-folder-row:Deeper");
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(deeper.center(), None, gpui::Modifiers::none());
    let ui = cx.update(|cx| crate::bookmarks_bar::ui_for(&browser.window, cx));
    cx.update(|cx| ui.update(cx, |ui, _| ui.close_all(true)));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(
            crate::bookmarks_bar::fit::HOVER_OPEN_MS * 2,
        ));
    cx.run_until_parked();
    assert!(
        cx.update(|cx| ui.read(cx).panels.is_empty()),
        "the hover that started before the close opens nothing"
    );
}

#[gpui::test]
fn moving_down_onto_a_subfolder_row_still_opens_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let work = seed(&browser);
    edits::add_folder(
        browser.host.store(),
        &profile(&browser),
        &work,
        None,
        "Deeper",
    )
    .unwrap();
    show_bar(&browser, cx);
    browser.click(cx, "bookmarks-bar-item:Work");
    let inside = browser.drawn(cx, "bookmark-folder-row:Inside");
    let deeper = browser.drawn(cx, "bookmark-folder-row:Deeper");
    assert!(deeper.top() > inside.top());
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(inside.center(), None, gpui::Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(deeper.center(), None, gpui::Modifiers::none());
    visual.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(
            crate::bookmarks_bar::fit::HOVER_OPEN_MS * 2,
        ));
    cx.run_until_parked();
    let ui = cx.update(|cx| crate::bookmarks_bar::ui_for(&browser.window, cx));
    assert!(
        cx.update(|cx| ui.read(cx).panels.iter().any(|panel| panel.level == 1)),
        "the row the pointer moved down to opens its submenu"
    );
}

fn tiles_in(
    browser: &Browser,
    cx: &mut TestAppContext,
    item: gpui::Bounds<gpui::Pixels>,
) -> Vec<gpui::Background> {
    browser.update(cx, |_, window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .into_iter()
            .filter(|quad| {
                let at = gpui::point(
                    gpui::px(quad.bounds.center().x.as_f32() / scale),
                    gpui::px(quad.bounds.center().y.as_f32() / scale),
                );
                item.contains(&at)
            })
            .map(|quad| quad.background)
            .collect()
    })
}

#[gpui::test]
fn bar_favicons_on_a_light_site_take_the_sites_ink_in_a_dark_window(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    show_bar(&browser, cx);
    browser.patch(cx, SettingsPatch::new().set("appearance", "dark"));
    let profile = profile(&browser);
    edits::add_url_to_bar(
        browser.host.store(),
        &profile,
        "W59 Lettered",
        "https://w59.example/",
    )
    .unwrap();
    edits::add_url_to_bar(
        browser.host.store(),
        &profile,
        "W59 Index",
        "http://127.0.0.1:8753/",
    )
    .unwrap();
    let active = browser.active();
    browser.update_page(
        cx,
        &active,
        ardia_state::actions::PageUpdate {
            theme_color: Some(Some(ardia_theme::RgbaColor::WHITE)),
            ..Default::default()
        },
    );
    browser.redraw(cx);
    assert!(browser.view(cx, |view| view.look().dark));
    let light_tile = gpui::Background::from(crate::primitives::theme_bridge::hsla(
        ardia_theme::tokens::LIGHT.favicon_tile,
    ));
    let dark_tile = gpui::Background::from(crate::primitives::theme_bridge::hsla(
        ardia_theme::tokens::DARK.favicon_tile,
    ));
    let item = browser.drawn(cx, "bookmarks-bar-item:W59 Lettered");
    let tiles = tiles_in(&browser, cx, item);
    assert!(
        tiles.contains(&light_tile),
        "the letter tile takes the light site's tile"
    );
    assert!(
        !tiles.contains(&dark_tile),
        "the dark window's tile vanishes on a light bar"
    );
    let secondary = crate::primitives::theme_bridge::hsla(
        ardia_theme::tokens::site_toolbar_roles(ardia_theme::RgbaColor::WHITE).secondary,
    );
    let window_palette = browser.view(cx, |view| view.look().p);
    let scoped = crate::bookmarks_bar::site_scoped(
        &window_palette,
        &crate::content::toolbar::ToolbarInk {
            fill: Some(gpui::white()),
            text: gpui::black(),
            secondary,
            icon: gpui::black(),
            icon_disabled: gpui::black(),
            hover: gpui::black(),
            pressed: gpui::black(),
            pill: gpui::black(),
            divider: gpui::black(),
        },
    );
    assert_ne!(window_palette.text_secondary, secondary);
    assert_eq!(
        scoped.text_secondary, secondary,
        "the globe for 127.0.0.1 draws in the site's secondary ink"
    );
    assert!(!scoped.dark);
}

const SOLO: &str = "https://solo.example/";

fn spoken_buttons(browser: &Browser, cx: &mut TestAppContext) -> Vec<String> {
    let window: gpui::AnyWindowHandle = browser.handle.into();
    window.with_view(cx, |_, window, _| window.activate_a11y_for_tests());
    browser.redraw(cx);
    let tree = window
        .with_view(cx, |_, window, _| window.a11y_tree_for_tests())
        .expect("an accessibility tree once assistive technology is active");
    tree.nodes
        .iter()
        .filter(|(_, node)| node.role() == gpui::accesskit::Role::Button)
        .map(|(_, node)| node.label().unwrap_or_default().to_owned())
        .collect()
}

fn bar_node(browser: &Browser, url: &str) -> ardia_state::bookmarks::BookmarkNode {
    let state = browser.state();
    let tree = state.bookmarks_of(&profile(browser)).unwrap();
    tree.children(tree.bar().as_str())
        .iter()
        .filter_map(|id| tree.get(id.as_str()))
        .find(|node| {
            matches!(node, ardia_state::bookmarks::BookmarkNode::Url { url: at, .. } if at == url)
        })
        .cloned()
        .unwrap_or_else(|| panic!("{url} is on the bar"))
}

fn assert_favicon_only(browser: &Browser, cx: &mut TestAppContext, url: &'static str) {
    browser.redraw(cx);
    let selector: &'static str = format!("bookmarks-bar-item:{url}").leak();
    let chip = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("the untitled {url} chip is on the bar"));
    let side = gpui::px(crate::bookmarks_bar::fit::ITEM);
    assert!(
        (chip.size.width - side).abs() <= gpui::px(0.5),
        "the untitled chip is {:?} wide, not a {side:?} square",
        chip.size.width
    );
    assert!(
        spoken_buttons(browser, cx).iter().any(|label| label == url),
        "the untitled chip still tells assistive technology its address"
    );
}

#[gpui::test]
fn an_untitled_bar_bookmark_shows_only_its_favicon(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = profile(&browser);
    edits::add_url_to_bar(
        browser.host.store(),
        &profile,
        "Alpha",
        "https://alpha.example/",
    )
    .unwrap();
    edits::add_url_to_bar(browser.host.store(), &profile, "  ", SOLO).unwrap();
    show_bar(&browser, cx);
    assert_favicon_only(&browser, cx, SOLO);
    let titled = browser.bounds(cx, "bookmarks-bar-item:Alpha").unwrap();
    assert!(titled.size.width > gpui::px(crate::bookmarks_bar::fit::ITEM));
}

#[gpui::test]
fn an_untitled_bar_folder_keeps_a_readable_name(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = profile(&browser);
    edits::add_folder_to_bar(browser.host.store(), &profile, "").unwrap();
    show_bar(&browser, cx);
    let folder = browser.drawn(cx, "bookmarks-bar-item:Untitled Folder");
    assert!(folder.size.width > gpui::px(crate::bookmarks_bar::fit::ITEM));
    assert!(
        spoken_buttons(&browser, cx)
            .iter()
            .any(|label| label == ardia_state::bookmarks::UNTITLED_FOLDER)
    );
}

#[gpui::test]
fn clearing_the_name_when_bookmarking_a_page_leaves_a_favicon_only_chip(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    show_bar(&browser, cx);
    browser.new_tab(cx, SOLO);
    browser.update(cx, |view, window, cx| {
        view.run_command("bookmarkPage", window, cx)
    });
    cx.run_until_parked();
    assert!(browser.bounds(cx, "bookmark-dialog").is_some());
    assert!(!bar_node(&browser, SOLO).title().is_empty());
    browser.keys(cx, "cmd-a backspace enter");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "bookmark-dialog").is_none());
    assert_eq!(bar_node(&browser, SOLO).title(), "");
    assert_favicon_only(&browser, cx, SOLO);
}

#[gpui::test]
fn adding_a_bookmark_without_a_name_keeps_it_untitled(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = profile(&browser);
    edits::add_url_to_bar(
        browser.host.store(),
        &profile,
        "Alpha",
        "https://alpha.example/",
    )
    .unwrap();
    show_bar(&browser, cx);
    browser.new_tab(cx, "ardia://bookmarks");
    browser.click(cx, "bookmarks-organize");
    browser.click(cx, "bookmark-menu:Add Page…");
    assert!(browser.bounds(cx, "bookmark-dialog").is_some());
    browser.click(cx, "bookmark-dialog-field:URL");
    browser.typed(cx, SOLO);
    browser.keys(cx, "enter");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "bookmark-dialog").is_none());
    assert_eq!(bar_node(&browser, SOLO).title(), "");
    assert_favicon_only(&browser, cx, SOLO);
}

#[gpui::test]
fn editing_a_bookmark_to_clear_its_name_persists_and_compacts(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = profile(&browser);
    edits::add_url_to_bar(browser.host.store(), &profile, "Solo", SOLO).unwrap();
    show_bar(&browser, cx);
    browser.new_tab(cx, "ardia://bookmarks");
    assert!(browser.bounds(cx, "bookmarks-bar-item:Solo").is_some());
    let row = browser.bounds(cx, "bookmark-row:Solo").unwrap();
    let mut visual = browser.visual(cx);
    visual.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Right,
        position: row.center(),
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    });
    visual.run_until_parked();
    browser.click(cx, "bookmark-menu:Edit…");
    assert!(browser.bounds(cx, "bookmark-dialog").is_some());
    browser.keys(cx, "cmd-a backspace enter");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "bookmark-dialog").is_none());
    assert_eq!(bar_node(&browser, SOLO).title(), "");
    assert!(browser.bounds(cx, "bookmarks-bar-item:Solo").is_none());
    assert_favicon_only(&browser, cx, SOLO);
    assert!(
        browser
            .bounds(cx, "bookmark-row:https://solo.example/")
            .is_some(),
        "the manager still lists the untitled bookmark by its address"
    );
    let root = std::env::temp_dir().join(format!(
        "ardia-untitled-bookmark-{}-{}",
        std::process::id(),
        ardia_state::store::now_ms()
    ));
    let data = ardia_state::persistence::DataDir::new(&root);
    let state = browser.state();
    ardia_state::persistence::documents::save_bookmarks(
        &data,
        state
            .bookmarks
            .iter()
            .map(|(key, tree)| (key, tree.as_ref())),
    )
    .unwrap();
    let loaded = ardia_state::persistence::documents::load_bookmarks(&data, 0);
    let _ = std::fs::remove_dir_all(&root);
    let node = loaded
        .values()
        .find_map(|tree| tree.find_url(SOLO))
        .expect("the saved bookmarks come back");
    assert_eq!(node.title(), "");
}

#[gpui::test]
fn dragging_an_untitled_bookmark_shows_a_square_ghost_with_a_centred_favicon(
    cx: &mut TestAppContext,
) {
    use crate::bookmarks_bar::fit;
    let browser = Browser::open(cx);
    let profile = profile(&browser);
    edits::add_url_to_bar(browser.host.store(), &profile, "", SOLO).unwrap();
    edits::add_url_to_bar(
        browser.host.store(),
        &profile,
        "Alpha",
        "https://alpha.example/",
    )
    .unwrap();
    show_bar(&browser, cx);
    let chip = browser
        .bounds(cx, "bookmarks-bar-item:https://solo.example/")
        .unwrap();
    let from = chip.center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::none());
    for step in 1..=6 {
        let at = gpui::point(from.x + gpui::px(6. * step as f32), from.y + gpui::px(20.));
        visual.simulate_mouse_move(at, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    }
    visual.run_until_parked();
    browser.redraw(cx);
    let ghost = browser.drawn(cx, "bookmarks-bar-ghost");
    let icon = browser.drawn(cx, "bookmarks-bar-ghost-icon");
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_up(
        gpui::point(from.x + gpui::px(36.), from.y + gpui::px(20.)),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    let near = |a: gpui::Pixels, b: gpui::Pixels| (a - b).abs() <= gpui::px(0.5);
    assert!(
        near(ghost.size.width, gpui::px(fit::ITEM)) && near(ghost.size.height, gpui::px(fit::ITEM)),
        "the ghost {ghost:?} is not a {} pt square",
        fit::ITEM
    );
    assert!(
        near(icon.size.width, gpui::px(fit::FAVICON))
            && near(icon.size.height, gpui::px(fit::FAVICON)),
        "the favicon {icon:?} is not full size"
    );
    assert!(
        near(icon.center().x, ghost.center().x) && near(icon.center().y, ghost.center().y),
        "the favicon {icon:?} is not centred in the ghost {ghost:?}"
    );
}

#[gpui::test]
fn an_untouched_bookmark_dialog_field_keeps_undo_and_redo_off_tab_history(cx: &mut TestAppContext) {
    use crate::primitives::text_input::{Redo, Undo};
    let browser = Browser::open(cx);
    browser.patch(cx, SettingsPatch::new().set("undoReopensClosedTab", true));
    show_bar(&browser, cx);
    seed(&browser);
    browser.new_tab(cx, "https://one.example/");
    browser.new_tab(cx, "https://two.example/");
    browser.update(cx, |view, window, cx| {
        let ctx = crate::bookmarks_bar::BarCtx::for_window(
            &view.host,
            &view.emit,
            &view.window_id,
            &view.look.p,
            false,
            cx,
        )
        .unwrap();
        crate::bookmarks_bar::bookmark_all_tabs(&ctx, window, cx);
    });
    browser.redraw(cx);
    assert!(browser.bounds(cx, "bookmark-dialog").is_some());
    let passed = std::rc::Rc::new(std::cell::Cell::new(0));
    cx.update(|cx| {
        let undos = passed.clone();
        cx.on_action(move |_: &Undo, _| undos.set(undos.get() + 1));
        let redos = passed.clone();
        cx.on_action(move |_: &Redo, _| redos.set(redos.get() + 1));
    });
    browser.host.take_calls();
    browser.keys(cx, "cmd-z cmd-shift-z");
    assert_eq!(passed.get(), 0, "the field kept both keys");
    assert!(
        !browser.host.take_calls().iter().any(|call| matches!(
            call,
            crate::mock::HostCall::AppCommand { command, .. }
                if command == "std:undo:" || command == "std:redo:"
        )),
        "nothing reached tab history"
    );
    assert!(browser.bounds(cx, "bookmark-dialog").is_some());
}

fn keys_reach_the_window(browser: &Browser, cx: &mut TestAppContext, case: &str) {
    assert!(
        browser.update(cx, |_, window, cx| window
            .focused(cx)
            .is_some_and(|focused| focused.is_rendered(window))),
        "{case}: keyboard focus is left on an element that is no longer drawn"
    );
    browser.keys(cx, "cmd-t");
    assert!(
        browser.view(cx, |v| v.panel().is_open()),
        "{case}: the new tab shortcut reaches the window"
    );
}

#[gpui::test]
fn window_shortcuts_still_work_after_bookmark_added_closes(cx: &mut TestAppContext) {
    use ardia_state::platform::Platform;
    for platform in Platform::ALL {
        for how in ["enter", "escape", "Done"] {
            let case = format!("{platform:?}, Bookmark Added closed with {how}");
            let browser = Browser::open_on(cx, platform);
            browser.new_tab(cx, SOLO);
            browser.redraw(cx);
            browser.run(cx, "bookmarkPage");
            browser.redraw(cx);
            assert!(
                browser
                    .bounds(cx, "bookmark-dialog-title:Bookmark Added")
                    .is_some(),
                "{case}: Bookmark Added opens"
            );
            match how {
                "Done" => browser.click(cx, "bookmark-dialog-button:Done"),
                keys => browser.keys(cx, keys),
            }
            browser.redraw(cx);
            assert!(browser.bounds(cx, "bookmark-dialog").is_none(), "{case}");
            keys_reach_the_window(&browser, cx, &case);
        }
    }
}

#[gpui::test]
fn window_shortcuts_still_work_after_the_new_folder_prompt_closes(cx: &mut TestAppContext) {
    use ardia_state::platform::Platform;
    for platform in Platform::ALL {
        let case = format!("{platform:?}, New Folder prompt closed with escape");
        let browser = Browser::open_on(cx, platform);
        seed(&browser);
        show_bar(&browser, cx);
        right_click(&browser, cx, "bookmarks-bar");
        browser.click(cx, "bookmark-menu:New Folder…");
        browser.redraw(cx);
        assert!(browser.bounds(cx, "bookmark-prompt").is_some(), "{case}");
        browser.keys(cx, "escape");
        browser.redraw(cx);
        assert!(browser.bounds(cx, "bookmark-prompt").is_none(), "{case}");
        keys_reach_the_window(&browser, cx, &case);
    }
}
