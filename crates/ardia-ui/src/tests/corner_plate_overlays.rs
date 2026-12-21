use ardia_state::model::Orientation;
use ardia_state::settings::SettingsPatch;
use ardia_state::shortcuts::Platform;
use ardia_state::tabs::FindState;
use ardia_state::{Action, TabId};
use gpui::{Bounds, Pixels, TestAppContext, WindowButton, WindowButtonLayout};

use super::support::Browser;
use crate::content::find_bar::{FIND_RIGHT, FIND_TOP};
use crate::window::caption_buttons::{draw_as, lay_out_as};

pub(super) struct Drawn;

impl Drawn {
    pub(super) fn on(platform: Platform, buttons: Option<WindowButtonLayout>) -> Drawn {
        draw_as(Some(platform));
        lay_out_as(Some(buttons));
        Drawn
    }
}

impl Drop for Drawn {
    fn drop(&mut self) {
        draw_as(None);
        lay_out_as(None);
        crate::sidebar::motion_clock::run_freely();
    }
}

const NO_BUTTONS: [Option<WindowButton>; 3] = [None, None, None];

pub(super) fn desktops() -> [(&'static str, Platform, Option<WindowButtonLayout>); 5] {
    use WindowButton::{Close, Maximize, Minimize};
    [
        ("Windows", Platform::Windows, None),
        (
            "Linux, buttons on the right",
            Platform::Linux,
            Some(WindowButtonLayout {
                left: NO_BUTTONS,
                right: [Some(Minimize), Some(Maximize), Some(Close)],
            }),
        ),
        (
            "Linux, close on the left, minimize and maximize on the right",
            Platform::Linux,
            Some(WindowButtonLayout {
                left: [Some(Close), None, None],
                right: [Some(Minimize), Some(Maximize), None],
            }),
        ),
        (
            "Linux, close alone on the right",
            Platform::Linux,
            Some(WindowButtonLayout {
                left: NO_BUTTONS,
                right: [Some(Close), None, None],
            }),
        ),
        (
            "Linux, buttons on the left",
            Platform::Linux,
            Some(WindowButtonLayout {
                left: [Some(Close), Some(Minimize), Some(Maximize)],
                right: NO_BUTTONS,
            }),
        ),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Panes {
    One,
    SideBySide,
    Stacked,
}

fn set(browser: &Browser, cx: &mut TestAppContext, key: &str, value: &str) {
    browser.patch(cx, SettingsPatch::new().set(key, value));
    browser.redraw(cx);
}

fn leaked(prefix: &str, tab: &TabId) -> &'static str {
    Box::leak(format!("{prefix}:{tab}").into_boxed_str())
}

fn points(bounds: Bounds<Pixels>) -> [f32; 4] {
    [
        f32::from(bounds.left()),
        f32::from(bounds.top()),
        f32::from(bounds.right()),
        f32::from(bounds.bottom()),
    ]
}

struct Scene {
    browser: Browser,
    tabs: Vec<TabId>,
}

impl Scene {
    fn open(
        cx: &mut TestAppContext,
        panes: Panes,
        address_bar: &str,
        sidebar_hidden: bool,
    ) -> Scene {
        let browser = Browser::open(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        set(&browser, cx, "windowButtons", "native");
        set(&browser, cx, "addressBar", address_bar);
        let first = browser.active();
        let tabs = if panes == Panes::One {
            vec![first]
        } else {
            let second = browser.new_tab(cx, "https://second.example/");
            browser.split_tabs(
                cx,
                vec![first.clone(), second.clone()],
                if panes == Panes::SideBySide {
                    Orientation::Horizontal
                } else {
                    Orientation::Vertical
                },
            );
            browser.activate_tab(cx, &first);
            vec![first, second]
        };
        if sidebar_hidden {
            browser.update(cx, |view, window, cx| {
                view.handle(crate::msg::Msg::command("toggleSidebar"), window, cx);
                view.snap_dock(0.0);
            });
        }
        for tab in &tabs {
            browser.act(
                cx,
                Action::SetFind {
                    tab: tab.clone(),
                    find: FindState {
                        open: true,
                        query: "corner".into(),
                        ..Default::default()
                    },
                },
            );
        }
        browser.redraw(cx);
        Scene { browser, tabs }
    }

    fn plate(&self, cx: &mut TestAppContext) -> Option<Bounds<Pixels>> {
        self.browser.bounds(cx, "caption-corner-plate")
    }

    fn page(&self, cx: &mut TestAppContext) -> Bounds<Pixels> {
        let page = self
            .browser
            .view(cx, |view| view.layout.map(|layout| layout.page()))
            .expect("the window is laid out");
        Bounds::new(
            gpui::point(gpui::px(page.x), gpui::px(page.y)),
            gpui::size(gpui::px(page.w), gpui::px(page.h)),
        )
    }

    fn bars(&self, cx: &mut TestAppContext) -> Vec<(Bounds<Pixels>, Bounds<Pixels>)> {
        let active = self.browser.active();
        let page = self.page(cx);
        self.tabs
            .iter()
            .map(|tab| {
                let selector = if *tab == active {
                    "find-bar"
                } else {
                    "find-bar-pane"
                };
                let bar = self
                    .browser
                    .bounds(cx, selector)
                    .unwrap_or_else(|| panic!("{tab}: {selector} is drawn"));
                let pane = if self.tabs.len() == 1 {
                    page
                } else {
                    self.browser
                        .bounds(cx, leaked("pane", tab))
                        .unwrap_or_else(|| panic!("{tab}: its pane is drawn"))
                };
                (bar, pane)
            })
            .collect()
    }
}

fn cleared_of(
    case: &str,
    bar: Bounds<Pixels>,
    pane: Bounds<Pixels>,
    plate: Option<Bounds<Pixels>>,
) -> bool {
    let [bar_left, bar_top, bar_right, bar_bottom] = points(bar);
    let [_, pane_top, pane_right, _] = points(pane);
    let side = pane_right - bar_right;
    assert!(
        (side - FIND_RIGHT).abs() < 0.5,
        "{case}: the bar keeps to its pane's right edge: {bar:?} in {pane:?}"
    );
    let beside = plate.filter(|plate| {
        let [left, _, right, bottom] = points(*plate);
        bar_left < right && bar_right > left && pane_top < bottom
    });
    let Some(plate) = beside else {
        assert!(
            (bar_top - pane_top - side).abs() < 0.5,
            "{case}: the bar's top gap matches its side gap {side}: {bar:?} in {pane:?}"
        );
        assert!(
            (bar_top - pane_top - FIND_TOP).abs() < 0.5,
            "{case}: a bar clear of the plate stays {FIND_TOP} pt under its pane's top: {bar:?} in {pane:?}"
        );
        return false;
    };
    let [left, top, right, bottom] = points(plate);
    let wide = bar_right.min(right) - bar_left.max(left);
    let tall = bar_bottom.min(bottom) - bar_top.max(top);
    assert!(
        wide <= 0.0 || tall <= 0.0,
        "{case}: the find bar {bar:?} overlaps the window buttons' corner plate {plate:?} by {wide:.1} x {tall:.1} pt"
    );
    assert!(
        (bar_top - bottom - FIND_TOP).abs() < 0.5,
        "{case}: the bar sits {FIND_TOP} pt under the plate at {bottom}: {bar:?}"
    );
    assert!(
        (bar_top - bottom - side).abs() < 0.5,
        "{case}: the gap under the plate matches the side gap {side}: {bar:?}"
    );
    true
}

#[gpui::test]
fn no_desktop_draws_a_corner_plate_and_every_find_bar_keeps_the_page_corner(
    cx: &mut TestAppContext,
) {
    for (desktop, platform, buttons) in desktops() {
        let _drawn = Drawn::on(platform, buttons);
        for panes in [Panes::One, Panes::SideBySide, Panes::Stacked] {
            let scene = Scene::open(cx, panes, "sidebar", true);
            let case = format!("{desktop}, {panes:?}");
            let plate = scene.plate(cx);
            assert_eq!(
                plate, None,
                "{case}: no platform draws a corner plate over the page"
            );
            let bars = scene.bars(cx);
            let cleared: Vec<bool> = bars
                .into_iter()
                .enumerate()
                .map(|(index, (bar, pane))| {
                    cleared_of(&format!("{case}, pane {index}"), bar, pane, plate)
                })
                .collect();
            assert_eq!(
                cleared,
                vec![false; cleared.len()],
                "{case}: every pane keeps its find bar in the page corner"
            );
        }
    }
}

#[gpui::test]
fn the_find_bar_keeps_the_page_corner_where_no_corner_plate_is_drawn(cx: &mut TestAppContext) {
    for (case, platform, address_bar, sidebar_hidden) in [
        ("macOS, sidebar hidden", Platform::Mac, "sidebar", true),
        (
            "Windows, address bar in the toolbar",
            Platform::Windows,
            "toolbar",
            true,
        ),
        (
            "Windows, sidebar docked",
            Platform::Windows,
            "sidebar",
            false,
        ),
        ("Linux, sidebar docked", Platform::Linux, "sidebar", false),
    ] {
        let _drawn = Drawn::on(platform, None);
        let scene = Scene::open(cx, Panes::One, address_bar, sidebar_hidden);
        assert_eq!(scene.plate(cx), None, "{case}: no corner plate");
        for (index, (bar, pane)) in scene.bars(cx).into_iter().enumerate() {
            assert!(
                !cleared_of(&format!("{case}, pane {index}"), bar, pane, None),
                "{case}: nothing to clear"
            );
        }
    }
}

#[gpui::test]
fn with_the_sidebar_hidden_the_cast_picker_and_handoff_card_keep_the_page_corner(
    cx: &mut TestAppContext,
) {
    use crate::host_data::{CastDevice, CastPanel};
    use crate::window::page_overlays::{HandoffCard, PageOverlay};
    use ardia_theme::layout::panel::POPOVER_MARGIN;
    use ardia_theme::tokens::space;
    let [windows, linux, ..] = desktops();
    for (desktop, platform, buttons) in [windows, linux, ("macOS", Platform::Mac, None)] {
        let _drawn = Drawn::on(platform, buttons);
        let browser = Browser::open(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        set(&browser, cx, "windowButtons", "native");
        set(&browser, cx, "addressBar", "sidebar");
        browser.update(cx, |view, window, cx| {
            view.handle(crate::msg::Msg::command("toggleSidebar"), window, cx);
            view.snap_dock(0.0);
        });
        let tab = browser.active();
        browser.host.set_cast_panel(
            tab.clone(),
            Some(CastPanel {
                tab: Some(tab.clone()),
                dialog_id: 7,
                header: String::new(),
                devices: vec![CastDevice {
                    id: "tv".into(),
                    name: "TV".into(),
                    modes: 2,
                    ..CastDevice::default()
                }],
                permission_rejected: false,
                screen: false,
            }),
        );
        browser.set_popover(
            cx,
            Some(ardia_state::windows::Popover::Cast(tab.clone(), 7)),
        );
        browser.host.set_page_overlay(
            tab,
            PageOverlay {
                handoff: Some(HandoffCard {
                    id: "corner".into(),
                    site: "bank.example".into(),
                    reason: "Solve the CAPTCHA".into(),
                    hint: None,
                    collapsed: false,
                }),
                ..Default::default()
            },
        );
        browser.redraw(cx);
        let plate = browser.bounds(cx, "caption-corner-plate");
        assert!(
            plate.is_none(),
            "{desktop}: Windows keeps its caption buttons in the reveal strip, and no platform draws a corner plate"
        );
        let page_top = browser
            .view(cx, |view| view.layout.map(|layout| layout.page().y))
            .expect("the window is laid out");
        let page_right = browser
            .view(cx, |view| view.layout.map(|layout| layout.page().right()))
            .expect("the window is laid out");
        let edge = page_top;
        for (selector, margin) in [("cast-popover", POPOVER_MARGIN), ("handoff-card", space::L)] {
            let drawn = browser
                .bounds(cx, selector)
                .unwrap_or_else(|| panic!("{desktop}: {selector} is drawn"));
            let [_, top, right, _] = points(drawn);
            assert!(
                (top - edge - margin).abs() < 0.5,
                "{desktop}: {selector} sits {margin} pt under {edge}: {drawn:?}"
            );
            assert!(
                (page_right - right - margin).abs() < 0.5,
                "{desktop}: {selector} keeps the same {margin} pt from the side: {drawn:?}"
            );
        }
    }
}

#[gpui::test]
fn toasts_keep_the_page_corner_where_no_corner_plate_is_drawn(cx: &mut TestAppContext) {
    use ardia_state::windows::{Toast, ToastKind};
    use ardia_theme::layout::panel::POPOVER_MARGIN;
    let [(desktop, platform, buttons), ..] = desktops();
    let _drawn = Drawn::on(platform, buttons);
    let scene = Scene::open(cx, Panes::One, "sidebar", true);
    let browser = &scene.browser;
    browser.act(
        cx,
        Action::PushToast {
            window: browser.window.clone(),
            toast: Toast {
                id: 1,
                kind: ToastKind::Error,
                message: "The download could not be saved because the folder is no longer there"
                    .into(),
                action: None,
                icon: None,
                created_at: ardia_state::store::now_ms(),
                expires_at: None,
            },
        },
    );
    browser.redraw(cx);
    for width in [1280.0, 560.0] {
        gpui::VisualTestContext::from_window(browser.handle.into(), cx)
            .simulate_resize(gpui::size(gpui::px(width), gpui::px(700.0)));
        browser.redraw(cx);
        let case = format!("{desktop}, {width} pt wide");
        assert_eq!(
            scene.plate(cx),
            None,
            "{case}: Windows keeps its caption buttons in the reveal strip, and no platform draws a corner plate"
        );
        let toast = browser
            .bounds(cx, "toast")
            .unwrap_or_else(|| panic!("{case}: the toast shows"));
        let page_top = f32::from(scene.page(cx).top());
        let [_, top, _, _] = points(toast);
        assert!(
            (top - page_top - POPOVER_MARGIN).abs() < 0.5,
            "{case}: the toast sits {POPOVER_MARGIN} pt under {page_top}: {toast:?}"
        );
    }
}

fn bare_layout(width: f32) -> crate::window::layout::ChromeLayout {
    bare_layout_on(width, false)
}

fn bare_layout_on(width: f32, trailing: bool) -> crate::window::layout::ChromeLayout {
    crate::window::layout::chrome_layout(crate::window::layout::LayoutInput {
        width,
        height: 800.0,
        layout: ardia_state::model::EffectiveLayout::ArcSidebar,
        inset: 9.0,
        sidebar_width: 236.0,
        trailing,
        dock: 0.0,
        peek: 0.0,
        compact: false,
        full_screen: false,
        titled_by_desktop: false,
        page_full_screen: false,
        has_sidebar: true,
        address: crate::window::layout::AddressChrome::Field,
        window_radius: crate::window::layout::WINDOW_CORNER_RADIUS,
        window_edge_radius: crate::window::layout::WINDOW_CORNER_RADIUS,
    })
}

fn touches(a: crate::window::layout::Rect, b: crate::window::layout::Rect) -> bool {
    const EPSILON: f32 = 0.01;
    a.x < b.right() - EPSILON
        && a.right() > b.x + EPSILON
        && a.y < b.bottom() - EPSILON
        && a.bottom() > b.y + EPSILON
}

fn toast_with(action: Option<&str>) -> ardia_state::windows::Toast {
    ardia_state::windows::Toast {
        id: 1,
        kind: ardia_state::windows::ToastKind::Info,
        message: "1Password wants to pair with this browser so it can fill your passwords".into(),
        action: action.map(str::to_owned),
        icon: None,
        created_at: 0,
        expires_at: None,
    }
}

#[test]
fn toast_placement_keeps_the_page_corner_without_a_corner_plate() {
    use crate::popovers::toast::{PASSWORD_APP_COPY, has_two_buttons, placement};
    use crate::window::caption_buttons::page_corner_plate;
    use ardia_theme::layout::panel::POPOVER_MARGIN;
    for (desktop, platform, buttons) in desktops() {
        let _drawn = Drawn::on(platform, buttons);
        let paired = toast_with(Some(PASSWORD_APP_COPY));
        assert!(has_two_buttons(&paired));
        let plain = toast_with(None);
        let layout = bare_layout(718.0);
        let page = layout.page();
        assert_eq!(
            page_corner_plate(&layout),
            None,
            "{desktop}: no platform draws a corner plate"
        );
        for (name, toast) in [("two buttons", &paired), ("one line", &plain)] {
            let top = placement::stack(&layout, page, &[toast]).top;
            let case = format!("{desktop}, {name}, page {} pt", page.w);
            assert_eq!(
                top,
                page.y + POPOVER_MARGIN,
                "{case}: the toast keeps the page corner"
            );
        }
    }
}

#[test]
fn the_extension_popup_fallback_keeps_the_page_corner_without_a_corner_plate() {
    use crate::popovers::extensions::{fallback_anchor, popup_origin};
    use crate::window::caption_buttons::page_corner_plate;
    use ardia_theme::layout::panel::POPOVER_MARGIN;
    for (desktop, platform, buttons) in desktops() {
        let _drawn = Drawn::on(platform, buttons);
        let width = 320.0;
        for (window, panel) in [(1280.0, 0.0), (1280.0, 1270.0)] {
            let mut layout = bare_layout(window);
            if panel > 0.0 {
                layout.reserve_side_panel_room(panel);
            }
            let case = format!("{desktop}, side panel {panel} pt");
            assert_eq!(
                page_corner_plate(&layout),
                None,
                "{case}: no platform draws a corner plate"
            );
            let anchor = fallback_anchor(&layout, width, window);
            let (left, top) = popup_origin(anchor, width, window);
            let page = layout.page();
            assert!(
                (top - page.y - POPOVER_MARGIN).abs() < 0.01,
                "{case}: the popup sits {POPOVER_MARGIN} pt under the page top: {top}"
            );
            if panel == 0.0 {
                assert!(
                    (page.right() - (left + width) - POPOVER_MARGIN).abs() < 0.01,
                    "{case}: and {POPOVER_MARGIN} pt from the page's side"
                );
            }
        }
    }
}

#[test]
fn the_downloads_popover_clears_a_hypothetical_plate_while_no_desktop_draws_one() {
    use crate::popovers::downloads::{FALLBACK_SIDEBAR_LEFT, MARGIN, clear_of_corner_plate, place};
    use crate::window::caption_buttons::page_corner_plate;
    use crate::window::layout::Rect;
    for (desktop, platform, buttons) in desktops() {
        let _drawn = Drawn::on(platform, buttons);
        for trailing in [true, false] {
            let layout = bare_layout_on(1280.0, trailing);
            let case = format!("{desktop}, sidebar on the right {trailing}");
            assert_eq!(
                page_corner_plate(&layout),
                None,
                "{case}: neither Windows nor Linux draws a corner plate"
            );
            let page = layout.page();
            let plate = Rect::new(page.right() - 170.0, page.y, 160.0, 40.0);
            let fallback = place((layout.width, layout.height), None, false, trailing, false);
            let placed = clear_of_corner_plate(fallback, Some(plate), 0.0);
            let top = placed.top.expect("the fallback opens downward");
            let opening = Rect::new(placed.left, top - MARGIN / 2.0, placed.width, 120.0);
            assert!(
                !touches(opening, plate),
                "{case}: the popover opening at {opening:?} crosses the plate {plate:?}"
            );
            if placed.left + placed.width <= plate.x {
                assert_eq!(placed, fallback, "{case}: clear of the plate it stays put");
            } else {
                assert_eq!(top, plate.bottom() + FALLBACK_SIDEBAR_LEFT, "{case}");
                assert_eq!(
                    layout.width - (placed.left + placed.width),
                    FALLBACK_SIDEBAR_LEFT,
                    "{case}: the gap under the plate matches the gap from the side"
                );
                assert_eq!(
                    placed.room,
                    fallback.room - (top - fallback.top.unwrap_or(top))
                );
            }
        }
    }
}

#[test]
fn the_selection_search_bar_clears_a_hypothetical_plate_while_no_desktop_draws_one() {
    use crate::site::model::{
        SELECTION_BAR_HEIGHT, SELECTION_GAP, SelectionRect, selection_place,
        selection_place_clear_of,
    };
    use crate::window::caption_buttons::page_corner_plate;
    use crate::window::layout::Rect;
    for (desktop, platform, buttons) in desktops() {
        let _drawn = Drawn::on(platform, buttons);
        let layout = bare_layout(1280.0);
        let page = layout.page();
        assert_eq!(
            page_corner_plate(&layout),
            None,
            "{desktop}: no platform draws a corner plate"
        );
        let plate = Rect::new(page.w - 170.0, 0.0, 160.0, 40.0);
        let width = 120.0;
        let area = (page.w, page.h);
        let near = SelectionRect {
            x: page.w - 140.0,
            y: 60.0,
            width: 120.0,
            height: 18.0,
        };
        let bar = |place: crate::site::model::SelectionPlace| {
            Rect::new(place.x, place.y, width, SELECTION_BAR_HEIGHT)
        };
        let before = selection_place(near, 1.0, area, width).expect("shown");
        assert!(
            touches(bar(before), plate),
            "{desktop}: above the text the bar sits under the plate"
        );
        let after = selection_place_clear_of(near, 1.0, area, width, Some(plate)).expect("shown");
        assert!(
            !touches(bar(after), plate),
            "{desktop}: {after:?} under {plate:?}"
        );
        assert!(!after.above);
        assert!(after.y >= near.y + near.height + SELECTION_GAP);
        let far = SelectionRect { x: 200.0, ..near };
        assert_eq!(
            selection_place_clear_of(far, 1.0, area, width, Some(plate)),
            selection_place(far, 1.0, area, width),
            "{desktop}: text away from the corner keeps its bar above"
        );
    }
}

#[test]
fn a_tall_extension_popup_keeps_its_bottom_in_a_short_window_without_a_corner_plate() {
    use crate::popovers::extensions::{
        POPUP_EDGE, POPUP_MIN, fallback_anchor, fitted_height, popup_origin,
    };
    use crate::window::caption_buttons::page_corner_plate;
    use ardia_theme::layout::panel::POPOVER_MARGIN;
    let [(desktop, platform, buttons), ..] = desktops();
    let _drawn = Drawn::on(platform, buttons);
    let mut layout = bare_layout(900.0);
    layout.height = 300.0;
    let (width, height) = (320.0, 360.0);
    assert_eq!(
        page_corner_plate(&layout),
        None,
        "{desktop}: no platform draws a corner plate"
    );
    let page = layout.page();
    let (_, top) = popup_origin(
        fallback_anchor(&layout, width, layout.width),
        width,
        layout.width,
    );
    assert!(
        (top - page.y - POPOVER_MARGIN).abs() < 0.01,
        "{desktop}: the popup starts {POPOVER_MARGIN} pt under the page top: {top}"
    );
    let fitted = fitted_height(height, top, layout.height);
    assert!(
        top + height > layout.height - POPUP_EDGE,
        "{desktop}: the full popup would run off the short window"
    );
    assert!(
        top + fitted <= layout.height - POPUP_EDGE + 0.01,
        "{desktop}: the popup ends inside the window: top {top}, height {fitted}"
    );
    assert_eq!(
        fitted_height(height, 17.0, 800.0),
        height,
        "room to spare keeps its size"
    );
    assert_eq!(fitted_height(height, 395.0, 400.0), POPUP_MIN.1);
}
