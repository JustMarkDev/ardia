use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, PageUpdate};
use gpui::accesskit::Action as A11yAction;
use gpui::{
    Bounds, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, PressMark,
    TestAppContext, point, px, size,
};

use super::support::{Browser, CLICK_REACH};
use crate::host_data::ExtensionItem;

const EXTENSIONS: [&str; 3] = ["Alpha", "Bravo", "Charlie"];
const EDGE: f32 = 1.0;
type Control = (&'static str, Option<&'static str>);

const TOOLBAR_CONTROLS: &[Control] = &[
    ("Hide Tabs", Some("toggleSidebar")),
    ("Go Back", Some("back")),
    ("Go Forward", Some("forward")),
    ("Refresh", Some("reload")),
    ("Edit Address", None),
    ("Bookmark This Page", Some("bookmarkPage")),
    ("Open Split View", Some("openSplitPane")),
    ("Site Controls", None),
    ("Alpha", None),
    ("Bravo", None),
    ("Charlie", None),
];
const DRAWN_OFF_MAC: &[Control] = &[
    ("Menu", None),
    ("Minimize", None),
    ("Maximize", None),
    ("Close", None),
];

struct Layout {
    name: &'static str,
    settings: &'static [(&'static str, &'static str)],
    compact: bool,
    bars: &'static [&'static str],
    controls: &'static [Control],
    unlabelled: &'static [&'static str],
    page_below: &'static str,
}

const LAYOUTS: &[Layout] = &[
    Layout {
        name: "toolbar",
        settings: &[],
        compact: false,
        bars: &["toolbar"],
        controls: TOOLBAR_CONTROLS,
        unlabelled: &[],
        page_below: "toolbar",
    },
    Layout {
        name: "compact toolbar",
        settings: &[],
        compact: true,
        bars: &["toolbar"],
        controls: TOOLBAR_CONTROLS,
        unlabelled: &[],
        page_below: "toolbar",
    },
    Layout {
        name: "address in the sidebar",
        settings: &[("addressBar", "sidebar")],
        compact: false,
        bars: &["sidebar-header", "arc-address", "sidebar-field-extensions"],
        controls: &[
            ("Hide Tabs", Some("toggleSidebar")),
            ("Go Back", Some("back")),
            ("Refresh", Some("reload")),
            ("Site Controls", None),
            ("Bookmark This Page", Some("bookmarkPage")),
            ("Alpha", None),
            ("Bravo", None),
            ("Charlie", None),
        ],
        unlabelled: &[],
        page_below: "content-card",
    },
    Layout {
        name: "horizontal tabs",
        settings: &[("tabLayout", "top")],
        compact: false,
        bars: &["tab-strip", "toolbar"],
        controls: &[
            ("Go Back", Some("back")),
            ("Go Forward", Some("forward")),
            ("Refresh", Some("reload")),
            ("Edit Address", None),
            ("Bookmark This Page", Some("bookmarkPage")),
            ("Open Split View", Some("openSplitPane")),
            ("Site Controls", None),
            ("Alpha", None),
            ("Bravo", None),
            ("Charlie", None),
        ],
        unlabelled: &["downloads-button"],
        page_below: "toolbar",
    },
];

#[derive(Clone, Debug)]
struct Target {
    label: String,
    bounds: Bounds<Pixels>,
}

fn extension(index: usize) -> ExtensionItem {
    ExtensionItem {
        id: format!("ext-{}", (b'a' + index as u8) as char),
        name: EXTENSIONS[index].into(),
        enabled: true,
        pinned: true,
        pinned_index: Some(index as u32),
        has_action: true,
        action_enabled: true,
        ..ExtensionItem::default()
    }
}

fn finished_download() -> Action {
    Action::UpsertDownload {
        download: Box::new(ardia_state::downloads::Download {
            id: ardia_state::DownloadId::new("report-1"),
            url: "https://files.example/report.pdf".into(),
            filename: "report.pdf".into(),
            path: "/tmp/report.pdf".into(),
            state: ardia_state::downloads::DownloadState::Finished,
            failure_reason: None,
            paused: false,
            dangerous: None,
            received: 25.0,
            total: 25.0,
            speed: 0.0,
            mime_type: "application/pdf".into(),
            profile: None,
            off_the_record: None,
            staging: None,
            start_time: None,
            file: None,
            extra: Default::default(),
        }),
    }
}

fn open_with_history(cx: &mut TestAppContext, layout: &Layout, history: bool) -> Browser {
    let browser = Browser::open_with(cx, |host| {
        host.set_extensions((0..EXTENSIONS.len()).map(extension).collect());
    });
    let mut patch = SettingsPatch::new()
        .set("windowButtons", "native")
        .set("addressBarButtons", "always")
        .set("addressBarAction", "bookmark")
        .set("compactToolbar", layout.compact);
    for (key, value) in layout.settings {
        patch = patch.set(key, *value);
    }
    browser.act(
        cx,
        Action::UpdateSettings {
            patch,
            from_sync: false,
        },
    );
    browser.act(cx, finished_download());
    browser.land_downloads(cx);
    let tab = browser.new_tab(cx, "https://example.com/article");
    browser.act(
        cx,
        Action::UpdatePage {
            tab,
            update: PageUpdate {
                can_go_back: Some(history),
                can_go_forward: Some(history),
                ..PageUpdate::default()
            },
        },
    );
    browser.redraw(cx);
    if crate::sidebar::motion_clock::stepped() {
        browser.settle_strip(cx);
    }
    browser
}

fn open(cx: &mut TestAppContext, layout: &Layout) -> Browser {
    open_with_history(cx, layout, true)
}

fn bar(
    browser: &Browser,
    cx: &mut TestAppContext,
    layout: &Layout,
    selector: &'static str,
) -> Bounds<Pixels> {
    browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{}: {selector} is on screen", layout.name))
}

fn top_bar_area(browser: &Browser, cx: &mut TestAppContext, layout: &Layout) -> Bounds<Pixels> {
    let bottom = layout
        .bars
        .iter()
        .map(|selector| bar(browser, cx, layout, selector).bottom())
        .fold(px(0.0), |lowest, bottom| lowest.max(bottom));
    let width = browser.update(cx, |_, window, _| window.viewport_size().width);
    Bounds::new(point(px(0.0), px(0.0)), size(width, bottom))
}

fn pressable_inside(
    browser: &Browser,
    cx: &mut TestAppContext,
    area: Bounds<Pixels>,
) -> Vec<Target> {
    browser.update(cx, |_, window, _| window.activate_a11y_for_tests());
    browser.redraw(cx);
    browser.redraw(cx);
    let (tree, scale) = browser.update(cx, |_, window, _| {
        (window.a11y_tree_for_tests(), window.scale_factor())
    });
    let tree = tree.expect("an accessibility tree once assistive technology is active");
    tree.nodes
        .iter()
        .filter(|(_, node)| node.supports_action(A11yAction::Click) && !node.is_disabled())
        .filter_map(|(_, node)| {
            let rect = node.bounds()?;
            let bounds = Bounds::from_corners(
                point(px(rect.x0 as f32 / scale), px(rect.y0 as f32 / scale)),
                point(px(rect.x1 as f32 / scale), px(rect.y1 as f32 / scale)),
            );
            let inside = bounds.size.width > px(2.0 * EDGE)
                && bounds.size.height > px(2.0 * EDGE)
                && area.contains(&bounds.center())
                && area.contains(&point(bounds.center().x, bounds.origin.y + px(EDGE)));
            inside.then(|| Target {
                label: node.label().unwrap_or_default().to_owned(),
                bounds,
            })
        })
        .collect()
}

fn press(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>, click_count: usize) {
    let mut visual = browser.visual(cx);
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count,
        first_mouse: false,
    });
    visual.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count,
    });
    visual.run_until_parked();
}

fn zooms(browser: &Browser, cx: &mut TestAppContext) -> usize {
    browser.visual(cx).titlebar_double_clicks()
}

fn still_open(browser: &Browser, cx: &mut TestAppContext) -> bool {
    cx.windows().contains(&browser.handle.into())
}

struct DoubleClick {
    zooms: usize,
    closed: bool,
}

fn double_click(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) -> DoubleClick {
    cx.executor().advance_clock(CLICK_REACH);
    let counter = browser.visual(cx).titlebar_double_click_counter();
    let before = counter();
    for click_count in [1, 2] {
        if still_open(browser, cx) {
            press(browser, cx, at, click_count);
        }
    }
    DoubleClick {
        zooms: counter() - before,
        closed: !still_open(browser, cx),
    }
}

fn double_click_zooms(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) -> usize {
    let outcome = double_click(browser, cx, at);
    assert!(!outcome.closed, "double-clicking {at:?} closed the window");
    outcome.zooms
}

const CLOSES_THE_WINDOW: &str = "Close";

fn spoken_as(browser: &Browser, (title, shortcut): Control) -> Vec<String> {
    let state = browser.state();
    let hint = shortcut.and_then(|id| crate::keybindings::hint(&state, id));
    std::iter::once(title.to_owned())
        .chain(hint.map(|hint| format!("{title} ({hint})")))
        .collect()
}

fn probes(target: &Target) -> [(&'static str, Point<Pixels>); 2] {
    let center = target.bounds.center();
    [
        (
            "top edge",
            point(center.x, target.bounds.origin.y + px(EDGE)),
        ),
        ("centre", center),
    ]
}

fn empty_band(browser: &Browser, cx: &mut TestAppContext, layout: &Layout) -> Point<Pixels> {
    let toolbar = bar(browser, cx, layout, "toolbar");
    let field = bar(browser, cx, layout, "url-field");
    assert!(
        field.origin.y > toolbar.origin.y + px(EDGE),
        "{}: the band above the address field is empty toolbar",
        layout.name
    );
    point(field.center().x, toolbar.origin.y + px(EDGE))
}

#[gpui::test]
fn double_clicking_any_top_bar_control_high_or_centred_never_zooms(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let platform = ardia_state::shortcuts::Platform::current();
    let off_mac: &[Control] = if platform.is_mac() {
        &[]
    } else if matches!(platform, ardia_state::shortcuts::Platform::Windows) {
        &[("Menu", None)]
    } else {
        DRAWN_OFF_MAC
    };
    for layout in LAYOUTS {
        let browser = open(cx, layout);
        let area = top_bar_area(&browser, cx, layout);
        let mut targets = pressable_inside(&browser, cx, area);
        for selector in layout.unlabelled {
            let bounds = bar(&browser, cx, layout, selector);
            assert!(
                area.contains(&bounds.center()),
                "{}: {selector} sits in the top bar",
                layout.name
            );
            targets.push(Target {
                label: (*selector).to_owned(),
                bounds,
            });
        }
        let labels: Vec<&str> = targets.iter().map(|t| t.label.as_str()).collect();
        for control in layout.controls.iter().chain(off_mac).copied() {
            let accepted = spoken_as(&browser, control);
            assert!(
                labels
                    .iter()
                    .any(|label| accepted.iter().any(|spoken| spoken == label)),
                "{}: one of {accepted:?} is swept, found {labels:?}",
                layout.name
            );
        }
        for target in &targets {
            for (spot, at) in probes(target) {
                let fresh = open(cx, layout);
                let outcome = double_click(&fresh, cx, at);
                assert_eq!(
                    outcome.zooms, 0,
                    "{}: double-clicking the {spot} of {:?} at {at:?} must not zoom the window",
                    layout.name, target.label
                );
                assert!(
                    !outcome.closed || target.label == CLOSES_THE_WINDOW,
                    "{}: double-clicking the {spot} of {:?} closed the window",
                    layout.name,
                    target.label
                );
                if !outcome.closed {
                    fresh.remove_window(cx);
                }
            }
        }
        browser.remove_window(cx);
    }
}

#[gpui::test]
fn double_clicking_the_top_of_the_page_never_zooms(cx: &mut TestAppContext) {
    for layout in LAYOUTS {
        let browser = open(cx, layout);
        let above = bar(&browser, cx, layout, layout.page_below);
        let card = bar(&browser, cx, layout, "content-card");
        let top = if layout.page_below == "content-card" {
            above.origin.y
        } else {
            above.bottom()
        };
        for inset in [EDGE, 4.0, 12.0] {
            for x in [
                card.origin.x + px(24.0),
                card.center().x,
                card.right() - px(24.0),
            ] {
                let at = point(x, top + px(inset));
                assert!(card.contains(&at), "{}: {at:?} is on the page", layout.name);
                assert_eq!(
                    double_click_zooms(&browser, cx, at),
                    0,
                    "{}: double-clicking the page {inset}px below its top at {at:?} must not zoom",
                    layout.name
                );
            }
        }
    }
}

#[gpui::test]
fn double_clicking_the_empty_top_bar_band_still_zooms_once(cx: &mut TestAppContext) {
    for layout in LAYOUTS
        .iter()
        .filter(|layout| layout.page_below == "toolbar")
    {
        let browser = open(cx, layout);
        let at = empty_band(&browser, cx, layout);
        assert_eq!(
            double_click_zooms(&browser, cx, at),
            1,
            "{}: the empty band above the controls is still the titlebar",
            layout.name
        );
    }
}

#[gpui::test]
fn a_press_in_another_window_between_two_band_clicks_never_zooms(cx: &mut TestAppContext) {
    let layout = &LAYOUTS[0];
    let first = open(cx, layout);
    let second = open(cx, layout);
    let band = empty_band(&first, cx, layout);
    let elsewhere = bar(&second, cx, layout, "content-card").center();
    cx.executor().advance_clock(CLICK_REACH);
    let before = zooms(&first, cx);
    press(&first, cx, band, 1);
    press(&second, cx, elsewhere, 1);
    press(&first, cx, band, 2);
    assert_eq!(
        zooms(&first, cx) - before,
        0,
        "a click in another window splits the pair even when the platform counts across windows"
    );
}

#[gpui::test]
fn a_disabled_nav_button_never_pairs_with_the_band_beside_it(cx: &mut TestAppContext) {
    let layout = &LAYOUTS[0];
    let browser = open_with_history(cx, layout, false);
    let back = bar(&browser, cx, layout, "toolbar-back");
    let toolbar = bar(&browser, cx, layout, "toolbar");
    assert!(
        back.origin.y > toolbar.origin.y + px(EDGE),
        "there is empty band above Back"
    );
    let above = point(back.center().x, toolbar.origin.y + px(EDGE));
    cx.executor().advance_clock(CLICK_REACH);
    let before = zooms(&browser, cx);
    press(&browser, cx, back.center(), 1);
    press(&browser, cx, above, 2);
    assert_eq!(
        zooms(&browser, cx) - before,
        0,
        "a first click on disabled Back and a second on the band are not one double click"
    );
    cx.executor().advance_clock(CLICK_REACH);
    let before = zooms(&browser, cx);
    press(&browser, cx, above, 1);
    press(&browser, cx, back.center(), 2);
    assert_eq!(
        zooms(&browser, cx) - before,
        0,
        "a first click on the band and a second on disabled Back are not one double click"
    );
    assert_eq!(
        double_click_zooms(&browser, cx, back.center()),
        1,
        "both clicks on disabled Back still zoom like the titlebar"
    );
}

#[test]
fn only_the_second_of_two_back_to_back_presses_on_one_target_zooms() {
    use crate::sidebar::header::{EMPTY_BAR, TitlebarGesture, titlebar_gesture};
    let press = |serial, clicks| PressMark {
        serial,
        clicks,
        target: EMPTY_BAR,
    };
    assert_eq!(titlebar_gesture(None, press(7, 1)), TitlebarGesture::Drag);
    assert_eq!(
        titlebar_gesture(Some(press(6, 1)), press(7, 2)),
        TitlebarGesture::Zoom
    );
    assert_eq!(
        titlebar_gesture(None, press(7, 2)),
        TitlebarGesture::Drag,
        "a second click whose first click hit a control is a fresh press on the band"
    );
    assert_eq!(
        titlebar_gesture(Some(press(5, 1)), press(7, 2)),
        TitlebarGesture::Drag,
        "another press came between the two band presses"
    );
    assert_eq!(
        titlebar_gesture(
            Some(PressMark {
                target: "toolbar-back",
                ..press(6, 1)
            }),
            press(7, 2)
        ),
        TitlebarGesture::Drag,
        "the two presses landed on different targets"
    );
    assert_eq!(
        titlebar_gesture(Some(press(6, 2)), press(7, 3)),
        TitlebarGesture::Rest,
        "a triple click zooms once and never toggles back"
    );
    assert_eq!(
        titlebar_gesture(Some(press(u64::MAX, 1)), press(0, 2)),
        TitlebarGesture::Zoom
    );
}

#[test]
fn right_clicking_a_linux_titlebar_ardia_draws_opens_the_desktops_window_menu() {
    use crate::sidebar::header::window_menu::desktop_owns_titlebar_menu;
    use ardia_state::shortcuts::Platform;
    assert!(desktop_owns_titlebar_menu(
        Platform::Linux,
        false,
        false,
        true
    ));
    assert!(!desktop_owns_titlebar_menu(
        Platform::Linux,
        false,
        false,
        false
    ));
    assert!(
        !desktop_owns_titlebar_menu(Platform::Linux, true, false, true),
        "a desktop titlebar above Ardia already has its own menu"
    );
    assert!(
        !desktop_owns_titlebar_menu(Platform::Linux, false, true, true),
        "full screen has no titlebar to stand in for"
    );
    for platform in [Platform::Mac, Platform::Windows] {
        assert!(
            !desktop_owns_titlebar_menu(platform, false, false, true),
            "{platform:?}"
        );
    }
}

#[gpui::test]
fn right_click_on_a_titlebar_requests_a_window_menu_at_the_pointer(cx: &mut TestAppContext) {
    let _linux = super::support::DrawnPlatform::on(cx, ardia_state::platform::Platform::Linux);
    for layout in LAYOUTS {
        let browser = open(cx, layout);
        let position = if layout.bars.contains(&"sidebar-header") {
            let header = bar(&browser, cx, layout, "sidebar-header");
            point(header.center().x, header.origin.y + px(EDGE))
        } else {
            empty_band(&browser, cx, layout)
        };
        let mut visual = browser.visual(cx);
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Right,
            position,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        visual.run_until_parked();
        assert_eq!(visual.take_window_menu(), Some(position), "{}", layout.name);
    }
}

#[gpui::test]
fn right_click_without_a_window_menu_keeps_the_sidebar_new_tab_menu(cx: &mut TestAppContext) {
    let _linux = super::support::DrawnPlatform::on(cx, ardia_state::platform::Platform::Linux);
    for (layout, selector, opens_new_tab) in [
        (&LAYOUTS[0], "toolbar-sidebar", false),
        (&LAYOUTS[2], "arc-sidebar-toggle", true),
    ] {
        let browser = open(cx, layout);
        let at = browser.drawn(cx, selector).center();
        let mut visual = browser.visual(cx);
        visual.set_window_controls(gpui::WindowControls {
            window_menu: false,
            ..Default::default()
        });
        visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        visual.run_until_parked();
        assert_eq!(visual.take_window_menu(), None);
        let menu = browser.view(cx, |view| view.ui.menu.clone());
        assert_eq!(
            menu,
            opens_new_tab.then_some((crate::msg::MenuTarget::NewTab, at)),
            "{selector}"
        );
    }
}

#[gpui::test]
fn right_clicking_the_app_menu_on_the_strip_or_floating_sidebar_keeps_new_tab(
    cx: &mut TestAppContext,
) {
    let _linux = super::support::DrawnPlatform::on(cx, ardia_state::platform::Platform::Linux);
    for (layout, floating) in [(&LAYOUTS[3], false), (&LAYOUTS[2], true)] {
        let browser = open(cx, layout);
        if floating {
            super::support::float_the_sidebar(&browser, cx);
            assert!(browser.bounds(cx, "peek-sidebar").is_some());
        }
        let at = browser.drawn(cx, "app-menu").center();
        let mut visual = browser.visual(cx);
        visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        visual.run_until_parked();
        assert_eq!(visual.take_window_menu(), None);
        assert_eq!(
            browser.view(cx, |view| view.ui.menu.clone()),
            Some((crate::msg::MenuTarget::NewTab, at)),
            "{}",
            layout.name
        );
    }
}

#[gpui::test]
fn appended_controls_can_grow_beside_a_replacement_toolbar(cx: &mut TestAppContext) {
    use crate::chrome_slots::{self, Composition, Contribution, SlotId};
    use gpui::prelude::*;

    let browser = open(cx, &LAYOUTS[0]);
    let toolbar = browser.bounds(cx, "toolbar").unwrap();
    let _handles = [Composition::Replace, Composition::Append].map(|mode| {
        cx.update(|cx| {
            chrome_slots::register(
                Contribution::new("fixture", SlotId::ToolbarRoot, mode, move |_, _| {
                    if mode == Composition::Replace {
                        gpui::div().size(px(24.)).flex_none().into_any_element()
                    } else {
                        gpui::div()
                            .debug_selector(|| "growing-control".into())
                            .flex_1()
                            .h(px(24.))
                            .into_any_element()
                    }
                }),
                cx,
            )
        })
    });
    browser.redraw(cx);
    let control = browser.bounds(cx, "growing-control").unwrap();
    assert_eq!(control.size.width, toolbar.size.width - px(24.));
}

#[gpui::test]
fn right_clicking_contributed_toolbar_controls_keeps_the_window_menu_closed(
    cx: &mut TestAppContext,
) {
    use crate::chrome_slots::{self, Composition, Contribution, SlotId};
    use gpui::prelude::*;

    let _linux = super::support::DrawnPlatform::on(cx, ardia_state::platform::Platform::Linux);
    let browser = open(cx, &LAYOUTS[0]);
    for root in [Composition::Wrap, Composition::Replace, Composition::Append] {
        let controls = [
            (SlotId::ToolbarRoot, root),
            (SlotId::ToolbarTrailing, Composition::Append),
            (SlotId::ToolbarLeading, Composition::Prepend),
            (SlotId::ToolbarOmnibox, Composition::Prepend),
            (SlotId::ToolbarExtensions, Composition::Append),
        ];
        let handles = controls.map(|(slot, mode)| {
            let selector = slot.as_str();
            cx.update(|cx| {
                chrome_slots::register(
                    Contribution::new("fixture", slot, mode, move |_, inner| {
                        let control = gpui::div()
                            .id(selector)
                            .debug_selector(move || selector.into())
                            .size(px(24.))
                            .flex_none()
                            .on_click(|_, _, _| {});
                        match inner {
                            Some(bar) => gpui::div()
                                .flex()
                                .size_full()
                                .child(bar)
                                .child(control)
                                .into_any_element(),
                            None => control.into_any_element(),
                        }
                    }),
                    cx,
                )
            })
        });
        browser.redraw(cx);
        for (slot, _) in controls {
            let selector = slot.as_str();
            let bounds = browser.drawn(cx, selector);
            let edge = bounds.bottom_right() - point(px(EDGE), px(EDGE));
            let left = point(bounds.left(), bounds.center().y);
            for at in [bounds.center(), edge, left] {
                let mut visual = browser.visual(cx);
                visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
                visual.run_until_parked();
                assert_eq!(
                    visual.take_window_menu(),
                    None,
                    "{root:?} {selector} at {at:?}"
                );
            }
        }
        let at = empty_band(&browser, cx, &LAYOUTS[0]);
        let mut visual = browser.visual(cx);
        visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        visual.run_until_parked();
        assert_eq!(visual.take_window_menu(), Some(at), "{root:?}");
        cx.update(|cx| {
            for handle in handles {
                assert!(handle.dispose(cx));
            }
        });
    }
}

#[gpui::test]
fn right_clicking_top_bar_controls_does_not_open_the_window_menu(cx: &mut TestAppContext) {
    let _linux = super::support::DrawnPlatform::on(cx, ardia_state::platform::Platform::Linux);
    for layout in LAYOUTS {
        let browser = open(cx, layout);
        let area = top_bar_area(&browser, cx, layout);
        let mut targets = pressable_inside(&browser, cx, area);
        for selector in layout.unlabelled {
            targets.push(Target {
                label: (*selector).to_owned(),
                bounds: bar(&browser, cx, layout, selector),
            });
        }
        assert!(!targets.is_empty());
        for target in targets {
            let browser = open(cx, layout);
            let mut visual = browser.visual(cx);
            visual.simulate_event(MouseDownEvent {
                button: MouseButton::Right,
                position: target.bounds.center(),
                modifiers: Modifiers::none(),
                click_count: 1,
                first_mouse: false,
            });
            visual.run_until_parked();
            assert_eq!(
                visual.take_window_menu(),
                None,
                "{} {}",
                layout.name,
                target.label
            );
            browser.remove_window(cx);
        }
        browser.remove_window(cx);
    }
}
