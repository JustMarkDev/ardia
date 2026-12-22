use ardia_state::model::{EffectiveLayout, Orientation};
use ardia_state::settings::SettingsPatch;
use ardia_state::shortcuts::Platform;
use ardia_state::tabs::SecurityState::{Dangerous, Insecure, Secure};
use ardia_state::windows::{Popover, WindowKind};
use ardia_state::{Action, PageUpdate, SplitId, TabId};
use gpui::accesskit::Role;
use gpui::{
    Focusable as _, Modifiers, MouseButton, Pixels, Point, TestAppContext, point, px, size,
};

use super::a11y_scenes::tree;
use super::motion_check::{visual, with_view, with_win};
use super::support::{
    Browser, CLICK_REACH, SteppedClock, activate, advance_frames, handle_of, page_holds_focus,
    popover, retry_frames, send_and_park, setting,
};
use super::usage_sharing::{Sharing, sharing_on};
use crate::UiHost;
use crate::content::pane_handle::USES;
use crate::host_data::MediaCapture;
use crate::mock::HostCall;
use crate::msg::MenuTarget;
use crate::window::caption_buttons::{draw_as, lay_out_as};

fn selector(prefix: &str, tab: &TabId) -> &'static str {
    Box::leak(format!("{prefix}:{tab}").into_boxed_str())
}

fn on_screen(browser: &Browser, cx: &mut TestAppContext, prefix: &str, tab: &TabId) -> bool {
    browser.bounds(cx, selector(prefix, tab)).is_some()
}

fn split_pair(browser: &Browser, cx: &mut TestAppContext) -> (TabId, TabId) {
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second.example");
    browser.split_tabs(
        cx,
        vec![first.clone(), second.clone()],
        Orientation::Horizontal,
    );
    browser.activate_tab(cx, &first);
    browser.settle_split_motion(cx);
    (first, second)
}

fn toolbarless_split(
    cx: &mut TestAppContext,
    key: &str,
    value: impl Into<serde_json::Value>,
) -> (Browser, TabId, TabId) {
    toolbarless_split_with(cx, SettingsPatch::new().set(key, value.into()))
}

fn toolbarless_split_with(
    cx: &mut TestAppContext,
    patch: SettingsPatch,
) -> (Browser, TabId, TabId) {
    let browser = Browser::open_with(cx, |host| host.enable_page_slots());
    browser.patch(cx, patch);
    let layout = browser
        .view(cx, |view| view.chrome_layout())
        .expect("laid out");
    assert!(layout.toolbarless(), "{:?} draws a toolbar", layout.layout);
    assert_eq!(layout.toolbar_row, 0.0);
    let (first, second) = split_pair(&browser, cx);
    (browser, first, second)
}

fn pane_centre(browser: &Browser, cx: &mut TestAppContext, index: usize) -> Point<Pixels> {
    let split = browser.drawn(cx, "split-view");
    let share = 0.25 + 0.5 * index as f32;
    point(
        split.origin.x + split.size.width * share,
        split.origin.y + split.size.height * 0.5,
    )
}

fn move_to(
    browser: &Browser,
    cx: &mut TestAppContext,
    at: Point<Pixels>,
    held: Option<MouseButton>,
) {
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, held, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

fn hover_pane(browser: &Browser, cx: &mut TestAppContext, index: usize) {
    let at = pane_centre(browser, cx, index);
    move_to(browser, cx, at, None);
    browser.settle_split_motion(cx);
}

fn press_label(nodes: &[super::a11y_scenes::Node], label: &str) -> usize {
    nodes
        .iter()
        .filter(|node| node.role == Role::Button && node.label == label && node.presses)
        .count()
}

fn the_hovered_pane_alone_shows_its_handle(cx: &mut TestAppContext, patch: SettingsPatch) {
    let _clock = SteppedClock::start();
    let (browser, first, second) = toolbarless_split_with(cx, patch);
    assert!(!on_screen(&browser, cx, "toolbar-pane-split", &first));
    assert!(!on_screen(&browser, cx, "pane-handle", &first));
    let before = tree(cx, browser.handle.into());

    hover_pane(&browser, cx, 0);
    let handle = browser.drawn(cx, selector("pane-handle", &first));
    assert!(on_screen(&browser, cx, "pane-handle-split", &first));
    assert!(on_screen(&browser, cx, "pane-handle-close", &first));
    assert!(!on_screen(&browser, cx, "pane-handle", &second));
    let split = browser.drawn(cx, "split-view");
    let pane_mid = f32::from(split.origin.x + split.size.width * 0.25);
    let split_width = f32::from(split.size.width);
    assert!((f32::from(handle.center().x) - pane_mid).abs() < split_width * 0.02);
    let below_top = f32::from(handle.origin.y - split.origin.y);
    assert!(below_top > 0.0 && below_top < f32::from(split.size.height) * 0.1);
    let after = tree(cx, browser.handle.into());
    assert_eq!(
        press_label(&after, "Split View"),
        press_label(&before, "Split View") + 1
    );
    assert_eq!(
        press_label(&after, "Close Pane"),
        press_label(&before, "Close Pane") + 1
    );

    hover_pane(&browser, cx, 1);
    assert!(!on_screen(&browser, cx, "pane-handle", &first));
    assert!(on_screen(&browser, cx, "pane-handle", &second));
}

#[gpui::test]
fn with_the_address_bar_in_the_sidebar_a_hovered_split_pane_shows_its_handle(
    cx: &mut TestAppContext,
) {
    the_hovered_pane_alone_shows_its_handle(cx, SettingsPatch::new().set("addressBar", "sidebar"));
}

#[gpui::test]
fn with_minimalism_on_a_hovered_split_pane_shows_its_handle(cx: &mut TestAppContext) {
    the_hovered_pane_alone_shows_its_handle(cx, SettingsPatch::new().set("minimalismMode", true));
}

#[gpui::test]
fn with_minimalism_on_in_top_tabs_a_hovered_split_pane_shows_its_handle(cx: &mut TestAppContext) {
    the_hovered_pane_alone_shows_its_handle(
        cx,
        SettingsPatch::new()
            .set("tabLayout", "top")
            .set("minimalismMode", true),
    );
}

#[gpui::test]
fn split_panes_with_a_toolbar_keep_their_buttons_there_and_show_no_handle(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    assert_ne!(
        browser.state().effective_layout(browser.window.as_str()),
        EffectiveLayout::ArcSidebar
    );
    let (first, second) = split_pair(&browser, cx);
    hover_pane(&browser, cx, 0);
    assert!(on_screen(&browser, cx, "toolbar-pane-split", &first));
    assert!(on_screen(&browser, cx, "toolbar-pane-close", &second));
    assert!(!on_screen(&browser, cx, "pane-handle", &first));
    assert!(!on_screen(&browser, cx, "pane-handle", &second));
}

fn click_at(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) {
    cx.executor().advance_clock(CLICK_REACH);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

struct ToolbarScene {
    _clock: SteppedClock,
}

impl Drop for ToolbarScene {
    fn drop(&mut self) {
        crate::content::developer_bar::TEST_DEVELOPER_BAR.set(false);
        draw_as(None);
        lay_out_as(None);
        crate::scale::set(1.0);
    }
}

fn three_panes(cx: &mut TestAppContext, history: bool) -> (ToolbarScene, Browser, [TabId; 3]) {
    toolbar_scene(cx, history, WindowKind::Main)
}

fn toolbar_scene(
    cx: &mut TestAppContext,
    history: bool,
    kind: WindowKind,
) -> (ToolbarScene, Browser, [TabId; 3]) {
    let scene = ToolbarScene {
        _clock: SteppedClock::start(),
    };
    draw_as(Some(Platform::Mac));
    let b = Browser::open_kind(cx, kind, |host| {
        host.enable_page_slots();
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("tabLayout", "sidebar")
                .set("addressBar", "toolbar")
                .set("sidebarWidth", 190)
                .set("pageFrame", 9)
                .set("showSidebarButton", true)
                .set("language", "en"),
            from_sync: false,
        });
    });
    let tabs = [
        b.active(),
        b.new_tab(cx, "https://birch.test"),
        b.new_tab(cx, "https://coral.test"),
    ];
    split_tabs(&b, cx, &tabs, Orientation::Horizontal);
    for tab in &tabs {
        update_page(&b, cx, tab, |page| {
            page.security = Some(if *tab == tabs[0] { Dangerous } else { Secure });
            page.can_go_back = Some(history);
            page.can_go_forward = Some(history);
            page.loading = Some(false);
        });
    }
    select_pane(&b, cx, &tabs[0]);
    with_win(&b, cx, |w, _| w.activate_a11y_for_tests());
    (scene, b, tabs)
}

fn split_tabs(b: &Browser, cx: &mut TestAppContext, tabs: &[TabId], orientation: Orientation) {
    let tabs = tabs.to_vec();
    b.act(cx, Action::SplitTabs { tabs, orientation });
}

fn update_page(
    b: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
    set: impl FnOnce(&mut PageUpdate),
) {
    let mut update = PageUpdate::default();
    set(&mut update);
    let tab = tab.clone();
    b.act(cx, Action::UpdatePage { tab, update });
}

fn select_pane(b: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    b.activate_tab(cx, tab);
}

fn set_shares(b: &Browser, cx: &mut TestAppContext, tab: &TabId, sizes: Vec<f64>) {
    let split = b.state().split_of(tab.as_str()).unwrap().id.clone();
    b.act(cx, Action::ResizeSplit { split, sizes });
}

fn resize(b: &Browser, cx: &mut TestAppContext, width: f32, height: f32) {
    visual(b, cx).simulate_resize(size(px(width), px(height)));
    for _ in 0..3 {
        crate::sidebar::motion_clock::advance(CLICK_REACH);
        cx.executor().advance_clock(CLICK_REACH);
        b.redraw(cx);
    }
}

fn focus_first_page(b: &Browser, cx: &mut TestAppContext, tabs: &[TabId; 3]) {
    activate(cx, b.handle.into());
    for (index, tab) in tabs.iter().enumerate() {
        b.host
            .set_native_views(tab.clone(), Some(handle_of(0x1000 * (index + 1))), None);
    }
    b.redraw(cx);
    let focused = with_view(b, cx, |view, window, cx| {
        view.natives.focus(&tabs[0], window, cx)
    });
    assert!(focused);
    advance_frames(b, cx, 3);
    assert!(page_holds_focus(b, cx, &tabs[0]));
}

fn assert_page_input(b: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    advance_frames(b, cx, retry_frames());
    assert_eq!(&b.active(), tab);
    assert!(page_holds_focus(b, cx, tab));
    assert_eq!(b.host.page_focus_asks().last(), Some(tab));
}

fn page_slot(b: &Browser, tab: &TabId) -> ardia_engine::Rect {
    b.host
        .measured_page_slots()
        .into_iter()
        .find(|(id, _)| id == tab)
        .expect("native page slot")
        .1
}

fn assert_handle_hole(b: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    let plate = b.drawn(cx, selector("pane-handle", tab));
    let button = b.bounds(cx, selector("pane-handle-split", tab)).unwrap();
    assert_eq!(button.intersect(&plate), button);
    let scale = with_win(b, cx, |w, _| w.scale_factor());
    let [left, top, right, bottom] = [plate.left(), plate.top(), plate.right(), plate.bottom()]
        .map(|edge| f64::from(f32::from(edge) * scale));
    let slot = page_slot(b, tab);
    let full = f64::from(15.0 * crate::scale::current() * scale);
    let radius = full.min((right - left).min(bottom - top) / 2.);
    assert!(left >= slot.x - 1.0 && right <= slot.x + slot.width + 1.0);
    assert!(top >= slot.y - 1.0 && bottom <= slot.y + slot.height + 1.0);
    let holes = b.host.measured_page_holes_for(tab);
    assert!(
        holes.iter().any(|hole| {
            let frame = hole.frame;
            (frame.x - left).abs() < 1.0
                && (frame.y - top).abs() < 1.0
                && (frame.x + frame.width - right).abs() < 1.0
                && (frame.y + frame.height - bottom).abs() < 1.0
                && (hole.radius - radius).abs() < if radius < full { 0.51 } else { 0.01 }
        }),
        "missing capsule cutout for {plate:?} in {holes:?}"
    );
}

fn panes(b: &Browser, first: &TabId) -> Vec<TabId> {
    b.state()
        .split_of(first.as_str())
        .expect("still split")
        .tab_ids()
}

fn forwards(b: &Browser) -> Vec<TabId> {
    b.host
        .take_calls()
        .into_iter()
        .filter_map(|call| match call {
            HostCall::Forward(tab) => Some(tab),
            _ => None,
        })
        .collect()
}

fn check_toolbar(b: &Browser, cx: &mut TestAppContext) {
    let layout = b.view(cx, |v| v.chrome_layout()).expect("laid out");
    let page = layout.page();
    let state = b.state();
    let split = state.split_of(b.active().as_str()).expect("still split");
    let panes =
        crate::content::split_view::pane_rects(split, page.w, page.h, layout.frame.split_gap);
    with_win(b, cx, |w, _| {
        let tree = w.a11y_tree_for_tests().expect("toolbar buttons");
        let scale = crate::scale::current() * w.scale_factor();
        let tolerance = 1.0 / scale;
        for (tab, rect) in panes {
            let left = page.x + rect.x;
            let right = left + rect.w;
            let top = if rect.y > 0.5 {
                page.y + rect.y
            } else {
                layout.card.y
            };
            let mut targets = Vec::new();
            let bar = gpui::Bounds::new(point(left, top), size(rect.w, layout.toolbar));
            let handle = w
                .debug_bounds(&format!("pane-handle:{tab}"))
                .map(|b| b.map(crate::scale::points));
            if let Some(close) = w.debug_bounds(&format!("toolbar-pane-close:{tab}")) {
                let row = gpui::Bounds::new(bar.origin, size(rect.w, layout.toolbar_row));
                let close = close.map(crate::scale::points);
                assert!(
                    !close.is_empty() && close.is_contained_within(&row.dilate(tolerance)),
                    "{tab}"
                );
            }
            for (_, node) in &tree.nodes {
                let label = node.label().unwrap_or_default().split(" (").next().unwrap();
                let in_field = match label {
                    "Connection is not secure"
                    | "Site Controls"
                    | "Show Original"
                    | "Hide Reader"
                    | "Open in Example"
                    | "Copy URL"
                    | "Bookmark This Page"
                    | "Pop-ups blocked on this page"
                    | "This page is using your camera" => true,
                    "Go Back" | "Go Forward" | "Refresh" | "Edit Address" | "Split View"
                    | "Close Pane" | "Pane Actions" | "Hide Tabs" | "Show Tabs" => false,
                    _ => continue,
                };
                let Some(bounds) = node.bounds().filter(|_| node.role() == Role::Button) else {
                    continue;
                };
                let [x, y, end, bottom] =
                    [bounds.x0, bounds.y0, bounds.x1, bounds.y1].map(|n| n as f32 / scale);
                let area = gpui::Bounds::from_corners(point(x, y), point(end, bottom));
                let center = area.center();
                if !bar.contains(&center) && handle.is_none_or(|plate| !plate.contains(&center)) {
                    continue;
                }
                assert!(
                    x >= left - tolerance && end <= right + tolerance && !area.is_empty(),
                    "{label} at {x}..{end} in {tab} at {left}..{right}"
                );
                targets.push((label, area, in_field));
            }
            let action = w
                .debug_bounds(&format!("toolbar-pane-split:{tab}"))
                .or_else(|| w.debug_bounds(&format!("pane-handle-split:{tab}")))
                .expect("every pane keeps its menu");
            assert!(crate::scale::points(action.left()) >= left - tolerance);
            assert!(crate::scale::points(action.right()) <= right + tolerance);
            for (i, &(label, area, inside)) in targets.iter().enumerate() {
                for &(other, rect, child) in &targets[..i] {
                    let valid = if label == "Edit Address" && child {
                        rect.is_contained_within(&area.dilate(tolerance))
                    } else if other == "Edit Address" && inside {
                        area.is_contained_within(&rect.dilate(tolerance))
                    } else {
                        let overlap = area.intersect(&rect).size;
                        overlap.width <= tolerance || overlap.height <= tolerance
                    };
                    assert!(valid, "{tab}: {label} {area:?} and {other} {rect:?}");
                }
            }
        }
    });
}

#[gpui::test]
fn a_click_over_disabled_forward_keeps_all_three_panes(cx: &mut TestAppContext) {
    let (_scene, b, tabs) = three_panes(cx, false);
    resize(&b, cx, 500., 400.);
    focus_first_page(&b, cx, &tabs);
    let at = point(px(351.), px(30.));
    b.host.take_calls();
    for try_disabled in [true, false] {
        b.click_at(cx, at);
        assert_eq!(panes(&b, &tabs[0]), tabs);
        assert_eq!(b.active(), tabs[1]);
        assert!(b.bounds(cx, "menu-forward").is_some());
        if try_disabled {
            b.click(cx, "menu-forward");
            assert!(forwards(&b).is_empty());
        }
        b.keys(cx, "escape");
        advance_frames(&b, cx, 4);
        assert!(b.bounds(cx, "context-menu").is_none());
        assert_eq!(b.active(), tabs[1]);
        assert!(page_holds_focus(&b, cx, &tabs[1]));
    }
    resize(&b, cx, 1280., 500.);
    check_toolbar(&b, cx);
    assert!(b.bounds(cx, "url-lock").unwrap().contains(&at));
    b.click_at(cx, at);
    assert_eq!(popover(&b), Some(Popover::SiteControls));
    assert_eq!(b.active(), tabs[0]);
    assert_eq!(panes(&b, &tabs[0]), tabs);
}

#[gpui::test]
fn pane_overflow_switches_devtools_for_the_chosen_site(cx: &mut TestAppContext) {
    use crate::DevToolsTool::{Console, Inspect, Network};

    let (_scene, b, tabs) = three_panes(cx, false);
    let tab = &tabs[1];
    crate::content::developer_bar::TEST_DEVELOPER_BAR.set(true);
    setting(
        &b,
        cx,
        "developerModeSites",
        serde_json::json!({"birch.test": true}),
    );
    b.host.hold_menus();
    for compact in [false, true] {
        setting(&b, cx, "compactToolbar", compact);
        for (share, field_visible) in [(1. / 3., true), (0.13, false)] {
            set_shares(&b, cx, tab, vec![0.4, share, 0.6 - share]);
            resize(&b, cx, 500., 600.);
            assert_eq!(
                pane_button(&b, cx, tab, "Edit Address").is_some(),
                field_visible,
                "share {share}, compact {compact}"
            );
            assert!(
                pane_button(&b, cx, tab, "Toggle Network Panel").is_none(),
                "share {share}, compact {compact}"
            );
            for (key, tool) in [
                ("console", Console),
                ("network", Network),
                ("inspect", Inspect),
            ] {
                select_pane(&b, cx, &tabs[0]);
                focus_first_page(&b, cx, &tabs);
                b.host.take_calls();
                b.click(cx, selector("toolbar-pane-split", tab));
                assert_eq!(
                    pane_tools(&b),
                    ["Toggle Console", "Toggle Network Panel", "Inspect Element"],
                    "share {share}, compact {compact}, pick {key}"
                );
                pick_native(&b, cx, key);
                advance_frames(&b, cx, 3);
                assert_eq!(&b.active(), tab);
                assert!(page_holds_focus(&b, cx, tab));
                assert!(
                    b.host
                        .calls()
                        .contains(&HostCall::DevToolsTool(tab.clone(), tool))
                );
            }
            b.host.take_calls();
            b.click(cx, selector("toolbar-pane-split", &tabs[2]));
            assert!(pane_tools(&b).is_empty());
            assert!(b.host.resolve_menu(None));
            cx.run_until_parked();
        }
    }
}

fn pane_tools(b: &Browser) -> Vec<String> {
    b.host
        .calls()
        .into_iter()
        .find_map(|call| match call {
            HostCall::ShowMenu(items) => Some(
                items
                    .into_iter()
                    .filter(|item| {
                        matches!(
                            item.id.as_str(),
                            "console"
                                | "network"
                                | "inspect"
                                | "javaScriptConsole"
                                | "devTools"
                                | "inspectElements"
                        )
                    })
                    .map(|item| item.title)
                    .collect(),
            ),
            _ => None,
        })
        .expect("pane overflow menu")
}

#[gpui::test]
fn reload_on_a_blank_pane_stays_disabled_in_the_menu(cx: &mut TestAppContext) {
    let (_scene, b, tabs) = three_panes(cx, false);
    update_page(&b, cx, &tabs[1], |page| page.url = Some(String::new()));
    resize(&b, cx, 500., 400.);
    b.click(cx, selector("toolbar-pane-split", &tabs[1]));
    b.host.take_calls();
    b.click(cx, "menu-reload");
    assert_eq!(b.active(), tabs[1]);
    assert_no_navigation(&b);
}

#[gpui::test]
fn folded_navigation_dismisses_a_changed_command_before_return(cx: &mut TestAppContext) {
    changed_command(cx, false);
}

#[gpui::test]
fn native_pane_menu_discards_a_changed_command(cx: &mut TestAppContext) {
    changed_command(cx, true);
}

fn assert_no_navigation(b: &Browser) {
    use HostCall::{Back, Forward, Reload, Stop};
    let navigated =
        |call: &HostCall| matches!(call, Stop(_) | Reload { .. } | Back(_) | Forward(_));
    assert!(!b.host.calls().iter().any(navigated));
}

fn pick_native(b: &Browser, cx: &mut TestAppContext, key: &str) {
    assert!(b.host.calls().iter().any(|call| matches!(call,
        HostCall::ShowMenu(items) if items.iter().any(|item| item.id == key && item.enabled)
    )));
    assert!(b.host.resolve_menu(Some(key.into())));
    cx.run_until_parked();
}

fn changed_command(cx: &mut TestAppContext, native: bool) {
    let (_scene, b, mut tabs) = three_panes(cx, true);
    let tab = b.new_tab(cx, "https://link.test");
    tabs[1] = tab.clone();
    let page = tabs[0].clone();
    b.act(cx, Action::SplitLinkTab { tab, page });
    let tab = &tabs[1];
    select_pane(&b, cx, &tabs[0]);
    update_page(&b, cx, tab, |page| {
        page.can_go_back = Some(true);
        page.can_go_forward = Some(true);
        page.loading = Some(false);
    });
    resize(&b, cx, 500., 600.);
    focus_first_page(&b, cx, &tabs);
    let menu = selector("toolbar-pane-split", tab);
    if native {
        b.host.hold_menus();
    }
    for (row, loading, back, changed) in [
        ("menu-reload", true, true, tab),
        ("menu-stop", false, true, tab),
        ("menu-back", false, false, tab),
        ("menu-back", false, true, tab),
        ("menu-reload", true, true, &tabs[0]),
    ] {
        b.host.take_calls();
        b.click(cx, menu);
        let key = row.strip_prefix("menu-").unwrap();
        if !native {
            let first = key == "back";
            b.keys(cx, if first { "down" } else { "down down down" });
            assert!(b.bounds(cx, row).is_some());
        }
        update_page(&b, cx, changed, |page| {
            page.loading = Some(loading);
            page.can_go_back = Some(back);
        });
        if native {
            pick_native(&b, cx, key);
        } else {
            assert_eq!(b.bounds(cx, "context-menu").is_none(), changed == tab);
            if changed != tab {
                assert!(b.bounds(cx, row).is_some());
            }
            b.keys(cx, "enter");
        }
        if changed != tab {
            break;
        }
        assert_page_input(&b, cx, tab);
        assert_eq!(panes(&b, &tabs[0]), tabs);
        assert_no_navigation(&b);
    }
    assert_page_input(&b, cx, tab);
    assert!(b.host.calls().contains(&HostCall::Reload {
        tab: tab.clone(),
        hard: false
    }));
}

#[gpui::test]
fn folded_and_expanded_navigation_act_on_the_chosen_pane(cx: &mut TestAppContext) {
    let (_scene, b, tabs) = three_panes(cx, true);
    resize(&b, cx, 500., 400.);
    focus_first_page(&b, cx, &tabs);
    let at = point(px(351.), px(30.));
    b.click_at(cx, at);
    assert_eq!(panes(&b, &tabs[0]), tabs);
    assert!(forwards(&b).is_empty());
    b.click(cx, "menu-forward");
    assert_page_input(&b, cx, &tabs[1]);
    assert_eq!(forwards(&b), [tabs[1].clone()]);
    resize(&b, cx, 1280., 500.);
    select_pane(&b, cx, &tabs[0]);
    b.click_at(cx, point(px(610.), px(30.)));
    assert_page_input(&b, cx, &tabs[1]);
    assert_eq!(forwards(&b), [tabs[1].clone()]);
    assert_eq!(panes(&b, &tabs[0]), tabs);
    resize(&b, cx, 500., 400.);
    b.click(cx, selector("toolbar-pane-split", &tabs[1]));
    b.keys(cx, "up");
    b.redraw(cx);
    let menu = b.bounds(cx, "context-menu").unwrap();
    let last = b.bounds(cx, "menu-closeSplit").unwrap();
    assert!(
        last.top() >= menu.top() && last.bottom() <= menu.bottom() && menu.bottom() <= px(400.)
    );
    b.click(cx, "menu-close");
    assert!(b.state().tab(tabs[1].as_str()).is_none());
    assert_eq!(panes(&b, &tabs[0]), [tabs[0].clone(), tabs[2].clone()]);
    let survivor = b.active();
    assert_page_input(&b, cx, &survivor);
    b.keys(cx, "cmd-l");
    b.typed(cx, "next");
    assert_eq!(b.view(cx, |view| view.panel().typed().to_owned()), "next");
    b.keys(cx, "escape");
    assert_page_input(&b, cx, &survivor);
}

#[gpui::test]
fn closing_a_pane_from_overflow_then_closing_the_split_keeps_page_input(cx: &mut TestAppContext) {
    let (_scene, b, tabs) = three_panes(cx, true);
    let outside = b.new_tab(cx, "https://outside.test");
    select_pane(&b, cx, &tabs[0]);
    b.host
        .set_native_views(outside.clone(), Some(handle_of(0x4000)), None);
    resize(&b, cx, 500., 400.);
    focus_first_page(&b, cx, &tabs);
    b.click(cx, selector("toolbar-pane-split", &tabs[1]));
    assert_eq!(b.active(), tabs[1]);
    b.keys(cx, "up");
    b.click(cx, "menu-close");
    advance_frames(&b, cx, 4);
    assert_eq!(panes(&b, &tabs[0]), [tabs[0].clone(), tabs[2].clone()]);
    let survivor = b.active();
    assert_page_input(&b, cx, &survivor);
    b.click(cx, selector("toolbar-pane-split", &tabs[2]));
    b.keys(cx, "up enter");
    assert_eq!(b.tab_count(), 1);
    assert_page_input(&b, cx, &outside);
}

#[gpui::test]
fn a_folded_pane_keeps_site_controls_address_editing_and_drag(cx: &mut TestAppContext) {
    let (_scene, b, tabs) = three_panes(cx, true);
    resize(&b, cx, 500., 400.);
    focus_first_page(&b, cx, &tabs);
    let menu = selector("toolbar-pane-split", &tabs[1]);
    b.click(cx, menu);
    assert_eq!(b.active(), tabs[1]);
    b.click(cx, "menu-siteControls");
    let panel = b.drawn(cx, "site-controls");
    let button = b.drawn(cx, menu);
    assert!(panel.left() <= button.center().x && panel.right() + px(1.) >= button.center().x);
    check_site_controls(&b, cx, &tabs[1]);
    select_pane(&b, cx, &tabs[0]);
    b.click(cx, menu);
    assert_eq!(b.active(), tabs[1]);
    let edit = b.drawn(cx, "menu-editAddress");
    move_to(&b, cx, edit.center(), None);
    b.keys(cx, "enter");
    advance_frames(&b, cx, 4);
    let panel = b.bounds(cx, "command-panel").unwrap();
    assert!(panel.size.width >= px(250.) && panel.left() >= px(0.) && panel.right() <= px(500.));
    assert_eq!(b.active(), tabs[1]);
    let url = with_view(&b, cx, |view, window, cx| {
        assert!(view.panel().input.focus_handle(cx).is_focused(window));
        view.panel().input.read(cx).text().to_owned()
    });
    assert_eq!(url, b.state().tab(tabs[1].as_str()).unwrap().url);
    b.typed(cx, "birch");
    assert_eq!(b.view(cx, |view| view.panel().typed().to_owned()), "birch");
    b.keys(cx, "escape");
    assert!(!b.view(cx, |view| view.panel().is_open()));
    assert_page_input(&b, cx, &tabs[1]);
    resize(&b, cx, 500., 400.);
    let start = b.bounds(cx, menu).unwrap().center();
    let end = pane_centre(&b, cx, 0);
    visual(&b, cx).simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    b.redraw(cx);
    move_to(&b, cx, end, Some(MouseButton::Left));
    assert!(b.bounds(cx, "pane-drag-ghost").is_some());
    b.keys(cx, "escape");
    visual(&b, cx).simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    b.redraw(cx);
    assert!(b.bounds(cx, "pane-drag-ghost").is_none());
    assert!(b.bounds(cx, "context-menu").is_none());
    assert_eq!(panes(&b, &tabs[0]), tabs);
}

fn check_site_controls(b: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    assert_page_input(b, cx, tab);
    assert_eq!(popover(b), Some(Popover::SiteControls));
    assert!(b.bounds(cx, "site-controls").is_some());
    let refresh = HostCall::RefreshSitePanel(tab.clone());
    assert!(b.host.calls().contains(&refresh));
    b.keys(cx, "escape");
    assert_eq!(popover(b), None);
}

fn translation(translated: bool) -> crate::site::SitePanel {
    crate::site::SitePanel {
        translate: crate::site::model::TranslateView {
            available: true,
            translated,
            source: Some("fr".into()),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn pane_button(
    b: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
    label: &str,
) -> Option<gpui::Bounds<Pixels>> {
    with_win(b, cx, |w, _| {
        let pane = w.debug_bounds(&format!("pane:{tab}")).unwrap();
        let tree = w.a11y_tree_for_tests().unwrap();
        let scale = w.scale_factor();
        tree.nodes.iter().find_map(|(_, node)| {
            if node.role() != Role::Button || !node.label()?.starts_with(label) {
                return None;
            }
            let rect = node.bounds()?;
            let [x, y, right, bottom] =
                [rect.x0, rect.y0, rect.x1, rect.y1].map(|v| px(v as f32 / scale));
            let bounds = gpui::Bounds::from_corners(point(x, y), point(right, bottom));
            (pane.left()..pane.right())
                .contains(&bounds.center().x)
                .then_some(bounds)
        })
    })
}

#[gpui::test]
fn split_address_field_actions_follow_the_focused_field(cx: &mut TestAppContext) {
    let (_scene, browser, tabs) = three_panes(cx, false);
    resize(&browser, cx, 1600., 600.);
    setting(&browser, cx, "addressBarButtons", "hover");
    setting(&browser, cx, "addressBarAction", "findOnPage");
    for (index, tab) in tabs.iter().enumerate() {
        browser.activate_tab(cx, tab);
        browser.redraw(cx);
        let other = &tabs[(index + 1) % tabs.len()];
        let field = pane_button(&browser, cx, other, "Edit Address").unwrap();
        move_to(&browser, cx, field.center(), None);
        assert_eq!(&browser.active(), tab);
        assert_eq!(
            browser.view(cx, |view| view.ui().toolbar_url_hover.clone()),
            Some(other.clone())
        );
        assert!(pane_button(&browser, cx, other, "Site Controls").is_some());
        assert!(pane_button(&browser, cx, other, "Find on Page").is_some());
        assert!(pane_button(&browser, cx, tab, "Site Controls").is_none());
        assert!(pane_button(&browser, cx, tab, "Find on Page").is_none());
        let field = pane_button(&browser, cx, tab, "Edit Address").unwrap();
        move_to(&browser, cx, field.center(), None);
        for pane in &tabs {
            assert_eq!(
                pane_button(&browser, cx, pane, "Site Controls").is_some(),
                pane == tab
            );
            assert_eq!(
                pane_button(&browser, cx, pane, "Find on Page").is_some(),
                pane == tab
            );
        }
        send_and_park(
            &browser,
            cx,
            crate::msg::Msg::ToolbarUrlHover(tab.clone(), false),
        );
        browser.redraw(cx);
        assert_eq!(
            browser.view(cx, |view| view.ui().toolbar_url_hover.clone()),
            Some(tab.clone())
        );
        assert!(pane_button(&browser, cx, tab, "Find on Page").is_some());
    }
}

#[gpui::test]
fn split_site_controls_use_the_clicked_button_and_tab(cx: &mut TestAppContext) {
    let (_scene, browser, tabs) = three_panes(cx, false);
    resize(&browser, cx, 1600., 600.);
    focus_first_page(&browser, cx, &tabs);
    setting(&browser, cx, "addressBarButtons", "always");
    for count in [3, 2] {
        if count == 2 {
            let split = browser
                .state()
                .split_of(tabs[0].as_str())
                .unwrap()
                .id
                .clone();
            browser.act(cx, Action::Unsplit { split });
            split_tabs(&browser, cx, &tabs[..count], Orientation::Horizontal);
        }
        for (index, tab) in tabs[..count].iter().enumerate() {
            browser.activate_tab(cx, &tabs[(index + 1) % count]);
            browser.redraw(cx);
            let button = pane_button(&browser, cx, tab, "Site Controls").unwrap();
            browser.host.take_calls();
            browser.click_at(cx, button.center());
            advance_frames(&browser, cx, 4);
            assert_eq!(&browser.active(), tab);
            let panel = browser.drawn(cx, "site-controls");
            assert!(
                panel.left() < button.center().x && panel.right() + px(1.) >= button.center().x
            );
            assert!(panel.top() >= button.bottom() - px(1.));
            check_site_controls(&browser, cx, tab);
        }
    }
}

#[gpui::test]
fn one_click_switches_site_controls_to_another_pane(cx: &mut TestAppContext) {
    for native in [false, true] {
        let (_scene, browser, tabs) = three_panes(cx, false);
        resize(&browser, cx, 1600., 600.);
        setting(&browser, cx, "addressBarButtons", "always");
        browser.host.set_native_popovers(native);
        if !native {
            with_win(&browser, cx, |window, _| window.activate_a11y_for_tests());
        }
        browser.activate_tab(cx, &tabs[0]);
        browser.redraw(cx);
        let left = pane_button(&browser, cx, &tabs[0], "Site Controls").unwrap();
        let right = pane_button(&browser, cx, &tabs[2], "Site Controls").unwrap();
        browser.click_at(cx, left.center());
        if !native {
            crate::sidebar::motion_clock::advance(crate::primitives::tokens::duration::LONG);
            advance_frames(&browser, cx, 4);
        } else {
            browser.redraw(cx);
        }
        assert_eq!(popover(&browser), Some(Popover::SiteControls));
        if native {
            browser
                .host
                .popover_event(crate::native_popover::PopoverEvent::Closed);
            cx.run_until_parked();
        }
        browser.host.take_calls();
        browser.click_at(cx, right.center());
        browser.redraw(cx);
        assert_eq!(browser.active(), tabs[2]);
        assert_eq!(popover(&browser), Some(Popover::SiteControls));
        assert!(
            browser
                .host
                .calls()
                .contains(&HostCall::RefreshSitePanel(tabs[2].clone()))
        );
        browser.remove_window(cx);
    }
}

#[gpui::test]
fn open_site_controls_follow_a_split_toolbar_resize(cx: &mut TestAppContext) {
    let (_scene, browser, tabs) = three_panes(cx, false);
    setting(&browser, cx, "addressBarButtons", "always");
    resize(&browser, cx, 1600., 600.);
    browser.activate_tab(cx, &tabs[1]);
    browser.redraw(cx);
    let button = pane_button(&browser, cx, &tabs[1], "Site Controls").unwrap();
    browser.click_at(cx, button.center());
    crate::sidebar::motion_clock::advance(crate::primitives::tokens::duration::LONG);
    advance_frames(&browser, cx, 4);
    let panel = browser.drawn(cx, "site-controls");

    resize(&browser, cx, 1380., 600.);
    let moved_button = pane_button(&browser, cx, &tabs[1], "Site Controls").unwrap();
    let moved_panel = browser.drawn(cx, "site-controls");
    let distance = moved_button.center().x - button.center().x;
    assert!(f32::from(distance).abs() > 40.);
    assert!(f32::from(moved_panel.right() - panel.right() - distance).abs() <= 2.);
    assert_eq!(popover(&browser), Some(Popover::SiteControls));
    assert_eq!(browser.active(), tabs[1]);
}

#[gpui::test]
fn closing_a_split_panel_over_its_field_leaves_no_single_pane_hover(cx: &mut TestAppContext) {
    let (_scene, b, tabs) = three_panes(cx, false);
    resize(&b, cx, 1600., 600.);
    setting(&b, cx, "addressBarButtons", "hover");
    let field = pane_button(&b, cx, &tabs[0], "Edit Address").unwrap();
    move_to(&b, cx, field.center(), None);
    let button = pane_button(&b, cx, &tabs[0], "Site Controls").unwrap();
    b.click_at(cx, button.center());
    b.redraw(cx);
    assert_eq!(popover(&b), Some(Popover::SiteControls));
    b.click_at(cx, field.center());
    b.redraw(cx);
    assert_eq!(popover(&b), None);
    move_to(&b, cx, point(px(400.), px(300.)), None);
    assert!(b.view(cx, |view| view.ui().toolbar_url_hover.is_none()));
    assert!(!b.view(cx, |view| view.ui().url_hover));
}

#[gpui::test]
fn hovering_a_single_field_action_keeps_its_target(cx: &mut TestAppContext) {
    let (_scene, b, tabs) = three_panes(cx, true);
    let tab = tabs[1].clone();
    resize(&b, cx, 967., 500.);
    let click = |cx: &mut TestAppContext, label: &str, expected: HostCall| {
        move_to(&b, cx, point(px(400.), px(300.)), None);
        let bounds = |cx: &mut TestAppContext| {
            pane_button(&b, cx, &tab, label).unwrap_or_else(|| panic!("missing {label}"))
        };
        let before = bounds(cx);
        assert!(b.view(cx, |view| view.ui().toolbar_url_hover.is_none()));
        let at = before.center();
        move_to(&b, cx, at, None);
        assert!(b.view(cx, |view| view.ui().toolbar_url_hover.as_ref()
            == Some(&tab)));
        assert_eq!(bounds(cx), before, "{label} moved on hover");
        check_toolbar(&b, cx);
        b.host.take_calls();
        b.click_at(cx, at);
        assert!(b.host.calls().contains(&expected), "{label}");
        assert_eq!(b.active(), tab);
        assert_eq!(panes(&b, &tabs[0]), tabs);
        assert_eq!(popover(&b), None);
    };
    b.host.set_site_panel(tab.clone(), translation(true));
    click(
        cx,
        "Show Original",
        HostCall::SiteAnswer(tab.clone(), crate::site::SiteAnswer::ToggleTranslation),
    );
    b.host.set_site_panel(tab.clone(), Default::default());
    b.host.set_reader(
        tab.clone(),
        crate::pages::reader::ReaderStatus {
            available: true,
            active: true,
        },
    );
    click(cx, "Hide Reader", HostCall::ToggleReader(tab.clone()));
    b.host.set_site_panel(tab.clone(), translation(false));
    resize(&b, cx, 1111., 500.);
    click(cx, "Hide Reader", HostCall::ToggleReader(tab.clone()));
    resize(&b, cx, 967., 500.);
    b.host.set_reader(tab.clone(), Default::default());
    b.host
        .set_installed_app(tab.clone(), Some("Example".into()));
    click(
        cx,
        "Open in Example",
        HostCall::PageCommand {
            tab: tab.clone(),
            command: crate::host::PageCommand::OpenInApp,
        },
    );
}

#[gpui::test]
fn site_controls_stay_reachable_as_a_translated_pane_expands_and_folds(cx: &mut TestAppContext) {
    let (_scene, b, tabs) = three_panes(cx, true);
    update_page(&b, cx, &tabs[0], |page| page.security = Some(Secure));
    focus_first_page(&b, cx, &tabs);
    for (compact, tab, folded, full, middle, wide) in [
        (false, &tabs[1], 961., 964., 985., 1036.),
        (true, &tabs[0], 835., 838., 862., 892.),
    ] {
        setting(&b, cx, "compactToolbar", compact);
        b.host.set_site_panel(tab.clone(), translation(true));
        let menu = selector("toolbar-pane-split", tab);
        let widths = [folded, full, middle, wide - 3.];
        let sweep = widths.into_iter();
        let expanded = [Some(wide), compact.then_some(943.)].into_iter().flatten();
        for width in sweep.clone().chain(expanded).chain(sweep.rev()) {
            select_pane(&b, cx, tab);
            move_to(&b, cx, point(px(400.), px(300.)), None);
            resize(&b, cx, width, 500.);
            let original = pane_button(&b, cx, tab, "Show Original").unwrap();
            move_to(&b, cx, original.center(), None);
            assert!(b.view(cx, |view| view.ui().toolbar_url_hover.as_ref() == Some(tab)));
            assert_eq!(pane_button(&b, cx, tab, "Show Original"), Some(original));
            assert_eq!(
                on_screen(&b, cx, "toolbar-pane-close", tab),
                width >= full,
                "compact={compact} width={width}"
            );
            check_toolbar(&b, cx);
            let site = pane_button(&b, cx, tab, "Site Controls");
            assert_eq!(site.is_some(), width == folded || width >= wide, "{width}");
            b.host.take_calls();
            if width >= wide {
                b.click_at(cx, site.unwrap().center());
            } else {
                b.click(cx, menu);
                assert_eq!(&b.active(), tab);
                assert_eq!(b.bounds(cx, "menu-forward").is_some(), width == folded);
                assert!(b.bounds(cx, "menu-closeSplit").is_some());
                b.click(cx, "menu-siteControls");
            }
            check_site_controls(&b, cx, tab);
            assert_eq!(panes(&b, &tabs[0]), tabs);
        }
        b.host.set_site_panel(tab.clone(), Default::default());
    }
}

const CAMERA_MENU: &str = "Pane Actions (This page is using your camera)";

fn capture(camera: bool, microphone: bool) -> MediaCapture {
    MediaCapture {
        camera,
        microphone,
        ..Default::default()
    }
}

pub(super) fn block_popup(b: &Browser, tab: &TabId) {
    use crate::site::model::{BlockedPopupItem, SitePage};
    b.host.set_site_page(
        tab.clone(),
        Some(SitePage {
            popups: vec![BlockedPopupItem {
                id: "blocked".into(),
                url: "https://birch.test/popup".into(),
                origin: "https://birch.test".into(),
            }],
            ..Default::default()
        }),
    );
}

#[gpui::test]
fn native_pane_actions_do_not_follow_a_tab_switch(cx: &mut TestAppContext) {
    let (_scene, b, tabs) = three_panes(cx, true);
    let [other, tab, _] = &tabs;
    let state = b.state();
    let url = |id: &TabId| &state.tab(id.as_str()).unwrap().url;
    assert_ne!(url(tab), url(other));
    block_popup(&b, tab);
    b.host.set_media_access(tab, capture(true, false));
    b.host.hold_menus();
    resize(&b, cx, 500., 600.);
    focus_first_page(&b, cx, &tabs);
    for key in ["editAddress", "siteControls", "popups"] {
        b.host.take_calls();
        select_pane(&b, cx, tab);
        b.click(cx, selector("toolbar-pane-split", tab));
        assert_eq!(&b.active(), tab);
        select_pane(&b, cx, other);
        pick_native(&b, cx, key);
        assert!(!b.view(cx, |v| v.panel().is_open()));
        assert_eq!(popover(&b), None);
        assert_page_input(&b, cx, other);
    }
    for key in ["popups", "forward"] {
        b.host.take_calls();
        b.click(cx, selector("toolbar-pane-split", tab));
        assert_eq!(&b.active(), tab);
        if key == "popups" {
            b.host.set_site_page(tab.clone(), None);
        } else {
            update_page(&b, cx, tab, |page| page.can_go_forward = Some(false));
        }
        pick_native(&b, cx, key);
        assert_no_navigation(&b);
        assert_eq!(popover(&b), None);
        assert_page_input(&b, cx, tab);
    }
}

#[gpui::test]
fn blocked_popups_follow_the_capturing_pane_through_resize(cx: &mut TestAppContext) {
    use crate::site::model::{PopupsAnswer, SiteAnswer};

    let (_scene, b, tabs) = three_panes(cx, true);
    let tab = &tabs[1];
    focus_first_page(&b, cx, &tabs);
    block_popup(&b, tab);
    let camera = capture(true, false);
    b.host.set_media_access(tab, camera);
    let menu = selector("toolbar-pane-split", tab);
    resize(&b, cx, 961., 600.);
    for width in [985., 1036., 985., 961., 500., 961., 985.] {
        select_pane(&b, cx, &tabs[0]);
        b.click(cx, menu);
        b.keys(cx, "down");
        assert!(b.bounds(cx, "context-menu").is_some());
        resize(&b, cx, width, 600.);
        assert!(b.bounds(cx, "context-menu").is_none());
        assert_page_input(&b, cx, tab);
        check_toolbar(&b, cx);
        let inline = pane_button(&b, cx, tab, "Pop-ups blocked on this page");
        assert_eq!(inline.is_some(), width == 1036. || width == 961.);
        let capture = if width == 500. {
            CAMERA_MENU
        } else {
            "This page is using your camera"
        };
        assert!(pane_button(&b, cx, tab, capture).is_some());
        b.host.take_calls();
        b.click(cx, menu);
        assert_eq!(&b.active(), tab);
        if let Some(button) = inline {
            assert!(b.bounds(cx, "menu-popups").is_none());
            b.keys(cx, "escape");
            b.click_at(cx, button.center());
        } else {
            assert!(b.bounds(cx, "menu-siteControls").is_some());
            b.click(cx, "menu-popups");
        }
        assert_page_input(&b, cx, tab);
        assert_eq!(popover(&b), Some(Popover::BlockedPopups));
        b.click(cx, "popups-once");
        assert!(b.host.calls().contains(&HostCall::SiteAnswer(
            tab.clone(),
            SiteAnswer::Popups(PopupsAnswer::OnlyOnce)
        )));
        assert_eq!(popover(&b), None);
        assert_eq!(panes(&b, &tabs[0]), tabs);
    }
    for access in [MediaCapture::default(), camera] {
        b.click(cx, menu);
        assert!(b.bounds(cx, "context-menu").is_some());
        assert_eq!(b.bounds(cx, "menu-popups").is_some(), !access.any());
        b.host.set_media_access(tab, access);
        b.redraw(cx);
        assert!(b.bounds(cx, "context-menu").is_none());
        let inline = pane_button(&b, cx, tab, "Pop-ups blocked on this page");
        assert_eq!(inline.is_some(), !access.any());
    }
    set_shares(&b, cx, tab, vec![0.492, 0.016, 0.492]);
    resize(&b, cx, 967., 600.);
    assert_handle_hole(&b, cx, tab);
    let handle = selector("pane-handle-split", tab);
    b.click(cx, handle);
    b.click(cx, "menu-popups");
    assert_eq!(popover(&b), Some(Popover::BlockedPopups));
    assert!(b.bounds(cx, "popups-once").is_some());
    b.keys(cx, "escape");
    assert_eq!(popover(&b), None);
    b.click(cx, handle);
    assert!(b.bounds(cx, "menu-popups").is_some());
    b.host.set_site_page(tab.clone(), None);
    b.redraw(cx);
    assert!(b.bounds(cx, "context-menu").is_none());
    b.click(cx, handle);
    assert!(b.bounds(cx, "menu-popups").is_none());
    b.keys(cx, "escape");
}

#[gpui::test]
fn copying_from_an_inactive_split_address_menu_uses_its_tab(cx: &mut TestAppContext) {
    let (_scene, browser, tabs) = three_panes(cx, true);
    resize(&browser, cx, 1600., 600.);
    let address = pane_button(&browser, cx, &tabs[1], "Edit Address").unwrap();
    let mut window = visual(&browser, cx);
    window.simulate_mouse_down(address.center(), MouseButton::Right, Modifiers::none());
    window.simulate_mouse_up(address.center(), MouseButton::Right, Modifiers::none());
    window.run_until_parked();
    browser.click(cx, "menu-copy");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    let state = browser.state();
    let tab = state.tab(tabs[1].as_str()).unwrap();
    assert_eq!(
        copied,
        crate::popovers::menu_items::link_text(&[tab], false)
    );
}

#[gpui::test]
fn right_clicking_a_badge_in_the_address_field_opens_the_url_menu(cx: &mut TestAppContext) {
    let _linux = super::support::DrawnPlatform::on(cx, Platform::Linux);
    let (_scene, b, tabs) = toolbar_scene(cx, true, WindowKind::Main);
    resize(&b, cx, 1600., 600.);
    let at = b.drawn(cx, "url-lock").center();
    let mut window = visual(&b, cx);
    window.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    window.run_until_parked();
    assert_eq!(window.take_window_menu(), None);
    let menu = b.view(cx, |view| view.ui.menu.clone());
    assert!(matches!(menu, Some((MenuTarget::UrlBar(tab, _), _)) if tab == tabs[0]));
}

#[gpui::test]
fn right_clicking_narrow_pane_badges_does_not_open_the_window_menu(cx: &mut TestAppContext) {
    let _linux = super::support::DrawnPlatform::on(cx, Platform::Linux);
    let (_scene, b, tabs) = toolbar_scene(cx, true, WindowKind::Incognito);
    b.toggle_sidebar(cx);
    set_shares(&b, cx, &tabs[0], vec![0.205, 0.4, 0.395]);
    resize(&b, cx, 500., 400.);
    for selector in ["url-incognito", "url-lock"] {
        let at = b.drawn(cx, selector).center();
        let mut window = visual(&b, cx);
        window.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        window.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        window.run_until_parked();
        assert_eq!(window.take_window_menu(), None, "{selector}");
    }
}

#[gpui::test]
fn an_incognito_split_keeps_the_badge_warning_and_camera(cx: &mut TestAppContext) {
    let (_scene, b, tabs) = toolbar_scene(cx, true, WindowKind::Incognito);
    let window = b.window.clone();
    b.act(cx, Action::ToggleSidebar { window });
    for (share, camera) in [
        (0.205, false),
        (0.205, true),
        (0.12, true),
        (0.026, true),
        (0.205, true),
    ] {
        set_shares(&b, cx, &tabs[0], vec![share, 0.4, 0.6 - share]);
        b.host.set_media_access(&tabs[0], capture(camera, false));
        resize(&b, cx, 500., 400.);
        check_toolbar(&b, cx);
        let pane = b.bounds(cx, selector("pane", &tabs[0])).unwrap();
        let badge = b.drawn(cx, "url-incognito");
        let lock = b.drawn(cx, "url-lock");
        let actions = b
            .bounds(cx, selector("toolbar-pane-split", &tabs[0]))
            .or_else(|| b.bounds(cx, selector("pane-handle-split", &tabs[0])))
            .unwrap();
        let minimum = if share == 0.026 { px(10.) } else { px(12.) };
        assert!(badge.size.width >= minimum && badge.size.height >= minimum);
        assert!(badge.left() >= pane.left());
        assert!(
            (badge.right() <= lock.left() && lock.right() <= actions.left())
                || (badge.bottom() <= lock.top() && lock.bottom() <= actions.top())
        );
        assert!(actions.right() <= pane.right());
        if share <= 0.12 {
            assert_handle_hole(&b, cx, &tabs[0]);
            let plate = b.bounds(cx, selector("pane-handle", &tabs[0])).unwrap();
            for target in [badge, lock, actions] {
                assert_eq!(target.intersect(&plate), target);
            }
        }
        with_win(&b, cx, |w, _| {
            assert_eq!(w.debug_bounds_count("url-incognito"), 1);
            let tree = w.a11y_tree_for_tests().unwrap();
            let count = |role, label| {
                tree.nodes
                    .iter()
                    .filter(|(_, n)| n.role() == role && n.label() == Some(label))
                    .count()
            };
            assert_eq!(count(Role::Group, "Incognito"), 1);
            assert_eq!(count(Role::Button, CAMERA_MENU), usize::from(camera));
        });
        b.click_at(cx, lock.center());
        assert_eq!(popover(&b), Some(Popover::SiteControls));
        b.keys(cx, "escape");
        assert_eq!(panes(&b, &tabs[0]), tabs);
    }
}

fn resize_across_boundary(
    b: &Browser,
    cx: &mut TestAppContext,
    tabs: &[TabId; 3],
    start: f32,
    height: f32,
    expands: bool,
) {
    let measure = |cx: &mut TestAppContext, width| {
        resize(b, cx, width, height);
        check_toolbar(b, cx);
        tabs.each_ref().map(|tab| {
            let inline = on_screen(b, cx, "toolbar-pane-split", tab);
            let expanded = on_screen(b, cx, "toolbar-pane-close", tab);
            assert_ne!(inline, on_screen(b, cx, "pane-handle-split", tab));
            if !inline {
                assert_handle_hole(b, cx, tab);
            } else if tab == &tabs[2] {
                assert!(b.host.measured_page_holes_for(tab).is_empty());
            }
            (page_slot(b, tab).width, inline, expanded)
        })
    };
    let steps = [0., 1., 2., 3., 4.].map(|offset| measure(cx, start + offset));
    for pair in steps.windows(2) {
        for ((before, row, close), (after, next_row, next_close)) in
            pair[0].into_iter().zip(pair[1])
        {
            assert!(
                before <= after && (!row || next_row) && (!close || next_close),
                "{pair:?}"
            );
        }
    }
    let (_, first_inline, first_close) = steps[0][2];
    let (_, last_inline, last_close) = steps[3][2];
    assert_eq!((first_inline, first_close), (expands, false));
    assert_eq!((last_inline, last_close), (true, expands));
    assert_eq!(measure(cx, start + 3.), steps[3]);
    click_last_pane_menu(b, cx, tabs, expands);
    for i in (0..3).rev() {
        assert_eq!(measure(cx, start + i as f32), steps[i]);
    }
}

fn click_last_pane_menu(b: &Browser, cx: &mut TestAppContext, tabs: &[TabId; 3], expanded: bool) {
    b.click(cx, selector("toolbar-pane-split", &tabs[2]));
    if expanded {
        let menu = b.view(cx, |view| view.ui().menu.clone()).unwrap().0;
        assert_eq!(menu, MenuTarget::SplitPane(tabs[2].clone()));
        b.keys(cx, "escape");
    } else {
        b.click(cx, "menu-forward");
        assert_eq!(forwards(b), [tabs[2].clone()]);
        assert_eq!(b.active(), tabs[2]);
        select_pane(b, cx, &tabs[0]);
    }
}

#[gpui::test]
fn dragging_the_first_divider_keeps_the_last_pane_and_its_controls_still(cx: &mut TestAppContext) {
    let (_scene, b, tabs) = three_panes(cx, true);
    for (tab, name) in tabs.iter().zip(["amber", "birch", "coral"]) {
        update_page(&b, cx, tab, |page| {
            page.url = Some(format!("http://{name}.test/"));
            page.security = Some(Insecure);
        });
    }
    resize_across_boundary(&b, cx, &tabs, 1024., 792., true);
    let menu = selector("toolbar-pane-split", &tabs[2]);
    let close = selector("toolbar-pane-close", &tabs[2]);
    let coral = |cx: &mut TestAppContext| {
        (
            page_slot(&b, &tabs[2]),
            b.bounds(cx, menu).unwrap(),
            b.bounds(cx, close),
        )
    };
    let divider = |cx: &mut TestAppContext| b.bounds(cx, "split-handle-0").unwrap().center();
    let left = MouseButton::Left;
    for (width, delta) in [(1007., -1.), (1008., 1.), (1009., -1.)] {
        resize(&b, cx, width, 792.);
        let before = coral(cx);
        for dx in [delta, -delta] {
            let start = divider(cx);
            let grab = point(start.x + px(10.), start.y);
            let end = point(grab.x + px(dx), grab.y);
            move_to(&b, cx, start, None);
            visual(&b, cx).simulate_mouse_down(start, left, Modifiers::none());
            move_to(&b, cx, grab, Some(left));
            move_to(&b, cx, end, Some(left));
            assert_eq!(divider(cx).x, start.x + px(dx));
            assert_eq!(coral(cx), before);
            visual(&b, cx).simulate_mouse_up(end, left, Modifiers::none());
            b.redraw(cx);
            assert_eq!(divider(cx).x, start.x + px(dx));
            assert_eq!(coral(cx), before);
            click_last_pane_menu(&b, cx, &tabs, before.2.is_some());
            assert_eq!(panes(&b, &tabs[0]), tabs);
        }
    }
}

#[gpui::test]
fn captions_leave_the_last_panes_menu_below_the_toolbar(cx: &mut TestAppContext) {
    let (_scene, b, tabs) = three_panes(cx, true);
    draw_as(Some(Platform::Linux));
    lay_out_as(Some(None));
    setting(&b, cx, "windowButtons", "native");
    update_page(&b, cx, &tabs[2], |page| page.security = Some(Dangerous));
    b.host.set_media_access(&tabs[2], capture(true, true));
    resize_across_boundary(&b, cx, &tabs, 757., 400., false);
    resize(&b, cx, 500., 400.);
    check_toolbar(&b, cx);
    let handle = b.drawn(cx, selector("pane-handle-split", &tabs[2]));
    let close = b.drawn(cx, "caption-close");
    assert!(close.bottom() <= handle.top());
    assert_handle_hole(&b, cx, &tabs[2]);
    with_win(&b, cx, |w, _| {
        assert_eq!(w.debug_bounds_count("url-lock"), 2);
        let label = "Pane Actions (This page is using your camera and microphone)";
        let tree = w.a11y_tree_for_tests().unwrap();
        assert!(tree.nodes.iter().any(|(_, n)| n.label() == Some(label)));
    });
    focus_first_page(&b, cx, &tabs);
    b.click_at(cx, handle.center());
    let forward = b.bounds(cx, "menu-forward").unwrap();
    move_to(&b, cx, forward.center(), None);
    b.keys(cx, "enter");
    assert_page_input(&b, cx, &tabs[2]);
    assert_eq!(forwards(&b), [tabs[2].clone()]);
    assert_eq!(panes(&b, &tabs[0]), tabs);
}

#[gpui::test]
fn sharing_with_the_address_in_the_sidebar_keeps_hover_handles(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (b, first, second) = toolbarless_split(cx, "addressBar", "sidebar");
    b.host.set_share_bar(
        &first,
        &second,
        crate::media::share::TabShare {
            id: 1,
            switchable: true,
            captured: first.clone(),
            origin: "https://meet.example".into(),
            dismissed: Default::default(),
        },
    );
    resize(&b, cx, 1000., 600.);
    assert!(b.bounds(cx, "share-bar").is_some());
    let layout = b.view(cx, |view| view.chrome_layout()).expect("laid out");
    assert!(layout.toolbar > 0.0 && layout.toolbar_row == 0.0);
    hover_pane(&b, cx, 0);
    assert_handle_hole(&b, cx, &first);
    hover_pane(&b, cx, 1);
    assert!(!on_screen(&b, cx, "pane-handle", &first));
    assert_handle_hole(&b, cx, &second);
    b.click(cx, selector("pane-handle-split", &second));
    let menu = b.view(cx, |view| view.ui().menu.clone());
    assert!(matches!(menu, Some((MenuTarget::SplitPane(tab), _)) if tab == second));
}

fn forward_from_handle(b: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    assert_handle_hole(b, cx, tab);
    b.click(cx, selector("pane-handle-split", tab));
    b.click(cx, "menu-forward");
    assert_eq!(forwards(b).as_slice(), std::slice::from_ref(tab));
}

fn stack(b: &Browser, cx: &mut TestAppContext, upper: &TabId, lower: &TabId) -> SplitId {
    b.act(
        cx,
        Action::DropIntoSplit {
            tab: lower.clone(),
            anchor: upper.clone(),
            side: ardia_state::splits::SplitSide::Bottom,
        },
    );
    b.state().split_of(upper.as_str()).unwrap().id.clone()
}

#[gpui::test]
fn a_short_stack_keeps_each_handle_in_its_own_page(cx: &mut TestAppContext) {
    let (_scene, b, [upper, lower, _]) = three_panes(cx, true);
    let split = stack(&b, cx, &upper, &lower);
    set_shares(&b, cx, &upper, vec![0.04, 0.96]);
    let restack = |cx: &mut TestAppContext, stack_sizes| {
        let split = split.clone();
        b.act(cx, Action::RestackSplit { split, stack_sizes });
    };
    restack(cx, [0.05, 0.95]);
    for height in [1000., 400., 1000.] {
        resize(&b, cx, 500., height);
        let plate = b.bounds(cx, selector("pane-handle", &upper)).unwrap();
        let lock = b.bounds(cx, "url-lock").unwrap();
        assert_eq!(lock.intersect(&plate), lock);
        b.click_at(cx, lock.center());
        assert_eq!(popover(&b), Some(Popover::SiteControls));
        b.keys(cx, "escape");
        for tab in [&upper, &lower] {
            forward_from_handle(&b, cx, tab);
        }
    }
    restack(cx, [0.95, 0.05]);
    resize(&b, cx, 1500., 400.);
    forward_from_handle(&b, cx, &lower);
    resize(&b, cx, 1500., 1200.);
    assert!(!on_screen(&b, cx, "pane-handle", &lower));
    check_toolbar(&b, cx);
}

#[gpui::test]
fn a_stacked_pane_gives_the_empty_toolbar_row_back_to_the_page(cx: &mut TestAppContext) {
    let (_scene, b, [lower, upper, _]) = three_panes(cx, true);
    stack(&b, cx, &upper, &lower);
    for share in [0.12, 0.5] {
        set_shares(&b, cx, &lower, vec![share, 1.0 - share]);
        resize(&b, cx, 500., 500.);
        let pane = b.bounds(cx, selector("pane", &lower)).unwrap();
        let scale = with_win(&b, cx, |w, _| w.scale_factor());
        let inset = page_slot(&b, &lower).y - f64::from(f32::from(pane.top()) * scale);
        check_toolbar(&b, cx);
        if share == 0.12 {
            assert!(inset.abs() <= 1.0);
            forward_from_handle(&b, cx, &lower);
        } else {
            assert!(!on_screen(&b, cx, "pane-handle", &lower));
            let menu = b
                .bounds(cx, selector("toolbar-pane-split", &lower))
                .unwrap();
            assert!(inset >= f64::from(f32::from(menu.bottom() - pane.top()) * scale) - 1.0);
        }
    }
}

#[gpui::test]
fn pane_controls_fit_through_resize_and_hover(cx: &mut TestAppContext) {
    let (_scene, b, tabs) = three_panes(cx, true);
    resize_across_boundary(&b, cx, &tabs, 961., 820., true);
    for width in [500., 735., 841., 961., 964., 1111., 1114., 1280., 500.] {
        resize(&b, cx, width, 500.);
        check_toolbar(&b, cx);
        if let Some(field) = b.bounds(cx, "url-field") {
            move_to(&b, cx, field.center(), None);
            check_toolbar(&b, cx);
        }
    }
    setting(&b, cx, "showSidebarButton", false);
    setting(&b, cx, "sidebarSide", "right");
    setting(&b, cx, "compactToolbar", true);
    setting(&b, cx, "interfaceScale", 1.25);
    resize(&b, cx, 500., 500.);
    check_toolbar(&b, cx);
    setting(&b, cx, "tabLayout", "top");
    resize(&b, cx, 500., 500.);
    check_toolbar(&b, cx);
    let split = b.state().split_of(tabs[0].as_str()).unwrap().id.clone();
    b.act(cx, Action::Unsplit { split });
    split_tabs(&b, cx, &tabs, Orientation::Vertical);
    resize(&b, cx, 500., 500.);
    check_toolbar(&b, cx);
}

#[gpui::test]
fn the_handle_opens_the_split_menu_and_closes_its_pane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let sharing = sharing_on("split-pane-handle-menu");
    let (browser, first, second) = toolbarless_split(cx, "addressBar", "sidebar");
    let _ = sharing.taken();

    hover_pane(&browser, cx, 0);
    let split = browser.drawn(cx, selector("pane-handle-split", &first));
    click_at(&browser, cx, split.center());
    let menu = browser.view(cx, |view| view.ui().menu.clone());
    assert!(matches!(menu, Some((MenuTarget::SplitPane(tab), _)) if tab == first));
    assert_eq!(sharing.take_one(USES), 1);
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::Menu(None), window, cx)
    });
    cx.run_until_parked();

    hover_pane(&browser, cx, 1);
    let close = browser.drawn(cx, selector("pane-handle-close", &second));
    click_at(&browser, cx, close.center());
    assert!(browser.state().tab(second.as_str()).is_none());
    let counts = sharing.taken();
    assert_eq!(Sharing::count_of(&counts, "split_pane_closes"), 1);
    assert_eq!(Sharing::count_of(&counts, USES), 0);
}

#[gpui::test]
fn a_drag_from_the_handle_keeps_it_and_hides_the_other_panes_handle(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let sharing = sharing_on("split-pane-handle-drag");
    let (browser, first, second) = toolbarless_split(cx, "minimalismMode", true);
    let _ = sharing.taken();

    hover_pane(&browser, cx, 0);
    let split = browser.drawn(cx, selector("pane-handle-split", &first));
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(split.center(), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    let far = pane_centre(&browser, cx, 1);
    move_to(&browser, cx, far, Some(MouseButton::Left));
    assert!(browser.bounds(cx, "pane-drag-ghost").is_some());
    assert!(on_screen(&browser, cx, "pane-handle", &first));
    assert!(!on_screen(&browser, cx, "pane-handle", &second));
    assert_eq!(sharing.take_one(USES), 1);

    browser.keys(cx, "escape");
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_up(far, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    browser.settle_split_motion(cx);
    assert!(browser.bounds(cx, "pane-drag-ghost").is_none());
    assert!(!on_screen(&browser, cx, "pane-handle", &first));
    assert!(on_screen(&browser, cx, "pane-handle", &second));
    let state = browser.state();
    let split = state.split_of(first.as_str()).expect("still split");
    assert_eq!(split.tab_ids(), vec![first, second]);
}
