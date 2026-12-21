use std::sync::Arc;

use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, PageUpdate};
use gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle, point, px};

use super::sharing::on as sharing_on;
use super::support::{Browser, CLICK_REACH, OpenWindow};
use crate::little_ardia::LittleArdiaWindowView;
use crate::mock::MockUiHost;
use crate::{OpenWindowTarget, UiHost, open_little_ardia_window};

fn press_left(browser: &Browser, cx: &mut TestAppContext, at: gpui::Point<gpui::Pixels>) {
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(at, MouseButton::Left, gpui::Modifiers::none());
    visual.simulate_mouse_up(at, MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
}

fn past_the_resize_edge(
    selector: &str,
    bounds: gpui::Bounds<gpui::Pixels>,
) -> gpui::Point<gpui::Pixels> {
    let inner = px(1.);
    match selector {
        "window-frame-drag-top" => point(bounds.center().x, bounds.bottom() - inner),
        "window-frame-drag-bottom" => point(bounds.center().x, bounds.top() + inner),
        "window-frame-drag-left" => point(bounds.right() - inner, bounds.center().y),
        _ => point(bounds.left() + inner, bounds.center().y),
    }
}

fn configure(browser: &Browser, cx: &mut TestAppContext, patch: SettingsPatch) {
    browser.act(
        cx,
        Action::UpdateSettings {
            patch,
            from_sync: false,
        },
    );
    browser.redraw(cx);
}

#[gpui::test]
fn pressing_any_eight_px_frame_edge_with_collapsed_sidebar_starts_a_window_drag(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("frame-drag-collapsed-8px");
    let browser = Browser::open_with(cx, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("pageFrame", 8)
                .set("addressBar", "sidebar")
                .set("autoHideTabs", true),
            from_sync: false,
        });
    });
    let _tab = browser.new_tab(cx, "https://example.com");
    browser.redraw(cx);
    let _ = sharing.taken("window_drags_native");

    assert!(browser.bounds(cx, "sidebar").is_none());
    assert!(browser.bounds(cx, "toolbar").is_none());

    for selector in [
        "window-frame-drag-top",
        "window-frame-drag-bottom",
        "window-frame-drag-left",
        "window-frame-drag-right",
    ] {
        let bounds = browser
            .bounds(cx, selector)
            .unwrap_or_else(|| panic!("{selector} should be present with an 8px frame"));
        press_left(&browser, cx, past_the_resize_edge(selector, bounds));
        assert_eq!(
            sharing.taken("window_drags_native"),
            1,
            "{selector} should start a native window drag"
        );
    }

    let card = browser.drawn(cx, "content-card");
    press_left(&browser, cx, card.center());
    assert_eq!(
        sharing.taken("window_drags_native"),
        0,
        "pressing inside the page card must not start a window drag"
    );
}

#[gpui::test]
fn docked_sidebar_header_outer_edge_drags_while_buttons_and_resize_handle_do_not(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("frame-drag-docked-sidebar");
    let browser = Browser::open(cx);
    let _tab = browser.new_tab(cx, "https://example.com");
    configure(
        &browser,
        cx,
        SettingsPatch::new()
            .set("pageFrame", 8)
            .set("addressBar", "sidebar")
            .set("showSidebarButton", true),
    );
    let _ = sharing.taken("window_drags_native");

    let header = browser.drawn(cx, "sidebar-header");
    assert_eq!(f32::from(header.origin.x), 0.0);
    press_left(
        &browser,
        cx,
        point(header.origin.x + px(12.0), header.origin.y + px(8.0)),
    );
    assert_eq!(
        sharing.taken("window_drags_native"),
        1,
        "pressing the outer 10px edge of sidebar-header should drag"
    );

    let top_frame = browser.drawn(cx, "window-frame-drag-top");
    press_left(
        &browser,
        cx,
        past_the_resize_edge("window-frame-drag-top", top_frame),
    );
    assert_eq!(sharing.taken("window_drags_native"), 1);

    let resize = browser.drawn(cx, "sidebar-resize");
    press_left(&browser, cx, resize.center());
    assert_eq!(
        sharing.taken("window_drags_native"),
        0,
        "pressing the sidebar resize handle must not start a window drag"
    );

    let toggle = browser.drawn(cx, "arc-sidebar-toggle");
    press_left(&browser, cx, toggle.center());
    assert_eq!(
        sharing.taken("window_drags_native"),
        0,
        "pressing a header button must not start a window drag"
    );
}

fn double_click(browser: &Browser, cx: &mut TestAppContext, at: gpui::Point<gpui::Pixels>) {
    cx.executor().advance_clock(CLICK_REACH);
    let mut visual = browser.visual(cx);
    for click_count in [1, 2] {
        visual.simulate_event(gpui::MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: gpui::Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        visual.simulate_event(gpui::MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: gpui::Modifiers::none(),
            click_count,
        });
    }
    visual.run_until_parked();
}

#[gpui::test]
fn double_clicking_any_frame_edge_moves_the_window_and_never_zooms(cx: &mut TestAppContext) {
    let sharing = sharing_on("frame-drag-double-click");
    let browser = Browser::open_with(cx, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("pageFrame", 8)
                .set("addressBar", "sidebar")
                .set("autoHideTabs", true),
            from_sync: false,
        });
    });
    let _tab = browser.new_tab(cx, "https://example.com");
    browser.redraw(cx);
    let _ = sharing.taken("window_drags_native");
    let zooms = browser.visual(cx).titlebar_double_click_counter();

    for selector in [
        "window-frame-drag-top",
        "window-frame-drag-bottom",
        "window-frame-drag-left",
        "window-frame-drag-right",
    ] {
        let bounds = browser
            .bounds(cx, selector)
            .unwrap_or_else(|| panic!("{selector} should be present with an 8px frame"));
        let at = past_the_resize_edge(selector, bounds);
        let mut visual = browser.visual(cx);
        visual.simulate_mouse_move(at, None, gpui::Modifiers::none());
        assert_eq!(
            visual.window_control_under_mouse(),
            None,
            "{selector} must not be a native caption, whose double-click Windows turns into a zoom"
        );
        let before = zooms();
        double_click(&browser, cx, at);
        assert_eq!(
            zooms() - before,
            0,
            "double-clicking {selector} must not zoom the window"
        );
        assert_eq!(
            sharing.taken("window_drags_native"),
            2,
            "each press on {selector} hands the move to the system"
        );
    }
}

#[gpui::test]
fn borderless_and_page_fullscreen_remove_frame_drag_strips(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://example.com");
    configure(&browser, cx, SettingsPatch::new().set("pageFrame", 0));
    assert!(browser.bounds(cx, "window-frame-drag-top").is_none());
    assert!(browser.bounds(cx, "window-frame-drag-bottom").is_none());

    configure(&browser, cx, SettingsPatch::new().set("pageFrame", 8));
    assert!(browser.bounds(cx, "window-frame-drag-top").is_some());

    browser.act(
        cx,
        Action::UpdatePage {
            tab,
            update: PageUpdate {
                fullscreen: Some(true),
                ..PageUpdate::default()
            },
        },
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "window-frame-drag-top").is_none());
    assert!(browser.bounds(cx, "window-frame-drag-bottom").is_none());
    assert!(browser.bounds(cx, "window-frame-drag-left").is_none());
    assert!(browser.bounds(cx, "window-frame-drag-right").is_none());
}

fn open_little_ardia(cx: &mut TestAppContext) -> WindowHandle<LittleArdiaWindowView> {
    cx.update(crate::bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new().set("pageFrame", 8),
        from_sync: false,
    });
    let id = host
        .open_window(WindowKind::LittleArdia, Some("https://example.com"))
        .expect("little ardia window");
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| {
            open_little_ardia_window(
                shared,
                OpenWindowTarget {
                    window_id: id,
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("little ardia opens")
        .downcast::<LittleArdiaWindowView>()
        .expect("little ardia view");
    handle.with_view(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    handle
}

#[gpui::test]
fn little_ardia_side_and_bottom_frame_edges_start_a_window_drag(cx: &mut TestAppContext) {
    let sharing = sharing_on("frame-drag-little-ardia");
    let handle = open_little_ardia(cx);
    let _ = sharing.taken("window_drags_native");

    for selector in [
        "window-frame-drag-bottom",
        "window-frame-drag-left",
        "window-frame-drag-right",
    ] {
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} should be present in Little Ardia"));
        let at = past_the_resize_edge(selector, bounds);
        visual.simulate_mouse_down(at, MouseButton::Left, gpui::Modifiers::none());
        visual.simulate_mouse_up(at, MouseButton::Left, gpui::Modifiers::none());
        visual.run_until_parked();
        assert_eq!(
            sharing.taken("window_drags_native"),
            1,
            "{selector} in Little Ardia should start a native window drag"
        );
    }
}

const SLOP_JITTER: f32 = 2.0;
const DRAG_TRAVEL: f32 = 40.0;

fn address_field(visual: &mut VisualTestContext) -> gpui::Bounds<gpui::Pixels> {
    visual.run_until_parked();
    let field = visual
        .debug_bounds("little-ardia-address")
        .expect("the address field is drawn");
    assert!(
        f32::from(field.size.width) > 3.0 * DRAG_TRAVEL,
        "the field is wide enough to keep the pointer on it while dragging: {field:?}"
    );
    field
}

fn bar_open(handle: &WindowHandle<LittleArdiaWindowView>, visual: &VisualTestContext) -> bool {
    handle
        .read_with(visual, |view, _| view.panel().is_open())
        .expect("open")
}

fn travel(visual: &mut VisualTestContext, from: gpui::Point<gpui::Pixels>, dx: f32) {
    visual.simulate_mouse_move(
        from + point(px(dx), px(0.0)),
        MouseButton::Left,
        gpui::Modifiers::none(),
    );
}

#[gpui::test]
fn dragging_little_ardias_address_field_moves_the_window_without_opening_the_bar(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("frame-drag-little-address-drag");
    let handle = open_little_ardia(cx);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let from = address_field(&mut visual).center();
    let _ = sharing.taken("window_drags_native");

    visual.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::none());
    assert_eq!(
        sharing.taken("window_drags_native"),
        0,
        "a press alone must wait: a native move started on the press would swallow the click"
    );
    travel(&mut visual, from, DRAG_TRAVEL / 4.0);
    travel(&mut visual, from, DRAG_TRAVEL / 2.0);
    travel(&mut visual, from, DRAG_TRAVEL);
    visual.simulate_mouse_up(
        from + point(px(DRAG_TRAVEL), px(0.0)),
        MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();

    assert_eq!(
        sharing.taken("window_drags_native"),
        1,
        "moving the pointer past the slop with the button held starts one native window drag"
    );
    assert!(
        !bar_open(&handle, &visual),
        "a release that ends a drag is not a click on the address"
    );
}

#[gpui::test]
fn a_fast_drag_that_leaves_the_address_field_on_its_first_move_still_moves_the_window(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("frame-drag-little-address-flick");
    let handle = open_little_ardia(cx);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let field = address_field(&mut visual);
    let from = field.center();
    let _ = sharing.taken("window_drags_native");

    visual.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::none());
    let below = from + point(px(0.0), field.size.height * 4.0);
    visual.simulate_mouse_move(below, MouseButton::Left, gpui::Modifiers::none());
    visual.simulate_mouse_move(
        below + point(px(DRAG_TRAVEL), px(0.0)),
        MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.simulate_mouse_up(below, MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();

    assert_eq!(
        sharing.taken("window_drags_native"),
        1,
        "one native window drag, even though the pointer left the field at once"
    );
    assert!(
        !bar_open(&handle, &visual),
        "the release that ends the drag opens nothing"
    );
}

#[gpui::test]
fn a_click_on_little_ardias_address_with_a_couple_of_points_of_jitter_still_opens_the_bar(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("frame-drag-little-address-click");
    let handle = open_little_ardia(cx);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let from = address_field(&mut visual).center();
    let _ = sharing.taken("window_drags_native");

    visual.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::none());
    travel(&mut visual, from, SLOP_JITTER);
    visual.simulate_mouse_up(
        from + point(px(SLOP_JITTER), px(0.0)),
        MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();

    assert_eq!(
        sharing.taken("window_drags_native"),
        0,
        "jitter inside the slop is still a click"
    );
    assert!(
        bar_open(&handle, &visual),
        "a click on the address opens the command bar from the field"
    );
}

#[gpui::test]
fn a_press_that_ended_just_off_the_address_does_not_lend_its_origin_to_the_next_press(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("frame-drag-little-address-stale");
    let handle = open_little_ardia(cx);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let field = address_field(&mut visual);
    let card = visual
        .debug_bounds("little-ardia-card")
        .expect("the page card is drawn");
    let _ = sharing.taken("window_drags_native");

    let on_edge = point(field.center().x, field.bottom() - px(1.0));
    let just_off = on_edge + point(px(0.0), px(SLOP_JITTER));
    visual.simulate_mouse_down(on_edge, MouseButton::Left, gpui::Modifiers::none());
    visual.simulate_mouse_move(just_off, MouseButton::Left, gpui::Modifiers::none());
    visual.simulate_mouse_up(just_off, MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
    assert!(
        !bar_open(&handle, &visual),
        "a release outside the field is not a click on it"
    );

    let on_card = card.center();
    visual.simulate_mouse_down(on_card, MouseButton::Left, gpui::Modifiers::none());
    travel(&mut visual, on_card, 1.0);
    visual.simulate_mouse_up(
        on_card + point(px(1.0), px(0.0)),
        MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();

    assert_eq!(
        sharing.taken("window_drags_native"),
        0,
        "a press on the page measures from where it began, not from the earlier press on the address"
    );
}

#[gpui::test]
fn a_drag_that_began_off_the_address_or_lost_its_button_never_moves_little_ardia(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("frame-drag-little-address-stray");
    let handle = open_little_ardia(cx);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let field = address_field(&mut visual);
    let card = visual
        .debug_bounds("little-ardia-card")
        .expect("the page card is drawn");
    let _ = sharing.taken("window_drags_native");

    let on_card = card.center();
    visual.simulate_mouse_down(on_card, MouseButton::Left, gpui::Modifiers::none());
    visual.simulate_mouse_move(field.center(), MouseButton::Left, gpui::Modifiers::none());
    visual.simulate_mouse_up(field.center(), MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        sharing.taken("window_drags_native"),
        0,
        "a press on the page that moves over the address field is not a field drag"
    );

    let from = field.center();
    visual.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::none());
    visual.simulate_mouse_move(
        from + point(px(DRAG_TRAVEL), px(0.0)),
        None,
        gpui::Modifiers::none(),
    );
    visual.simulate_mouse_up(from, MouseButton::Left, gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        sharing.taken("window_drags_native"),
        0,
        "pointer travel after the button came up is not a drag"
    );
}

struct DrawnAsLinux;

impl DrawnAsLinux {
    fn on() -> DrawnAsLinux {
        crate::window::caption_buttons::draw_as(Some(ardia_state::shortcuts::Platform::Linux));
        DrawnAsLinux
    }
}

impl Drop for DrawnAsLinux {
    fn drop(&mut self) {
        crate::window::caption_buttons::draw_as(None);
    }
}

const RESIZE_EDGES: [(&str, gpui::ResizeEdge); 8] = [
    ("resize-edge-top", gpui::ResizeEdge::Top),
    ("resize-edge-bottom", gpui::ResizeEdge::Bottom),
    ("resize-edge-left", gpui::ResizeEdge::Left),
    ("resize-edge-right", gpui::ResizeEdge::Right),
    ("resize-edge-top-left", gpui::ResizeEdge::TopLeft),
    ("resize-edge-top-right", gpui::ResizeEdge::TopRight),
    ("resize-edge-bottom-left", gpui::ResizeEdge::BottomLeft),
    ("resize-edge-bottom-right", gpui::ResizeEdge::BottomRight),
];

fn decorate(browser: &Browser, cx: &mut TestAppContext, decorations: gpui::Decorations) {
    cx.simulate_window_decorations_change(browser.handle.into(), decorations);
    browser.redraw(cx);
}

#[gpui::test]
fn a_linux_window_drawing_its_own_frame_resizes_from_its_open_edges(cx: &mut TestAppContext) {
    let _linux = DrawnAsLinux::on();
    let sharing = sharing_on("own-frame-resize-edges");
    let browser = Browser::open(cx);
    configure(&browser, cx, SettingsPatch::new().set("pageFrame", 8));
    let _ = sharing.taken("window_resizes_native");
    let _ = sharing.taken("window_drags_native");
    let size = browser.update(cx, |_, window, _| window.viewport_size());
    for (selector, edge) in RESIZE_EDGES {
        let grip = browser
            .bounds(cx, selector)
            .unwrap_or_else(|| panic!("{selector} is drawn on a window with its own frame"));
        let name = format!("{edge:?}");
        let touches = [
            ("Top", grip.top() == px(0.)),
            ("Bottom", grip.bottom() == size.height),
            ("Left", grip.left() == px(0.)),
            ("Right", grip.right() == size.width),
        ];
        for (side, on_it) in touches {
            assert_eq!(
                on_it,
                name.contains(side),
                "{selector} {grip:?} and the {side} edge"
            );
        }
        press_left(&browser, cx, grip.center());
        let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
        let count = |field: &str| counts.get(field).and_then(serde_json::Value::as_u64);
        assert_eq!(count("window_resizes_native"), Some(1), "{selector}");
        assert_eq!(count("window_drags_native"), None, "{selector}");
        let visual = browser.visual(cx);
        assert_eq!(visual.take_window_resize_edges(), vec![edge], "{selector}");
    }

    decorate(
        &browser,
        cx,
        gpui::Decorations::Client {
            tiling: gpui::Tiling {
                right: true,
                ..Default::default()
            },
        },
    );
    for (selector, _) in RESIZE_EDGES {
        assert_eq!(
            browser.bounds(cx, selector).is_some(),
            !selector.contains("right"),
            "{selector} with the right edge tiled"
        );
    }
    for selector in ["resize-edge-top", "resize-edge-bottom"] {
        let grip = browser.drawn(cx, selector);
        assert_eq!(
            grip.right(),
            size.width,
            "{selector} runs to the tiled right edge, leaving no gap where its corner was"
        );
    }

    decorate(&browser, cx, gpui::Decorations::Server);
    for (selector, _) in RESIZE_EDGES {
        assert!(
            browser.bounds(cx, selector).is_none(),
            "{selector}: the desktop resizes a window it decorates"
        );
    }

    decorate(
        &browser,
        cx,
        gpui::Decorations::Client {
            tiling: gpui::Tiling::default(),
        },
    );
    browser.update(cx, |_, window, _| window.zoom_window());
    browser.redraw(cx);
    for (selector, _) in RESIZE_EDGES {
        assert!(
            browser.bounds(cx, selector).is_none(),
            "{selector}: a maximized window has no resize edges"
        );
    }
}

fn presses_below_the_band(browser: &Browser, cx: &mut TestAppContext) -> Vec<(i32, i32, u64, u64)> {
    let size = browser.update(cx, |_, window, _| window.viewport_size());
    let edge = crate::window::client_frame::EDGE;
    let mut outcomes = Vec::new();
    for y in [edge + 0.5, edge + 2.0, edge + 3.5] {
        let mut x = crate::window::client_frame::CORNER + 1.0;
        while x < f32::from(size.width) - crate::window::client_frame::CORNER - 1.0 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(800));
            let _ = ardia_telemetry::counts::take(sharing_on_now().as_ref());
            press_left(browser, cx, point(px(x), px(y)));
            let counts = ardia_telemetry::counts::take(sharing_on_now().as_ref());
            let count = |field: &str| {
                counts
                    .get(field)
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0)
            };
            outcomes.push((
                x as i32,
                (y * 2.0) as i32,
                count("window_drags_native"),
                count("window_resizes_native"),
            ));
            x += 37.0;
        }
    }
    outcomes
}

fn sharing_on_now() -> Option<ardia_telemetry::consent::Consent> {
    ardia_telemetry::consent_now()
}

fn opened_as(
    cx: &mut TestAppContext,
    patch: SettingsPatch,
    decorations: gpui::Decorations,
) -> Browser {
    let browser = Browser::open(cx);
    let _tab = browser.new_tab(cx, "https://example.com");
    configure(&browser, cx, patch);
    decorate(&browser, cx, decorations);
    browser.settle_strip(cx);
    browser
}

#[gpui::test]
fn the_own_frame_takes_no_press_below_its_resize_band_from_the_window_drag_regions(
    cx: &mut TestAppContext,
) {
    let _linux = DrawnAsLinux::on();
    let _clock = super::support::SteppedClock::start();
    let _sharing = sharing_on("own-frame-keeps-top-drags");
    let own_frame = gpui::Decorations::Client {
        tiling: gpui::Tiling::default(),
    };
    for (layout, address, hidden_tabs) in [
        ("sidebar", "toolbar", false),
        ("sidebar", "sidebar", false),
        ("sidebar", "toolbar", true),
        ("top", "toolbar", false),
    ] {
        let patch = || {
            SettingsPatch::new()
                .set("windowButtons", "hidden")
                .set("tabLayout", layout)
                .set("addressBar", address)
                .set("autoHideTabs", hidden_tabs)
        };
        let case = format!("{layout} tabs, address in the {address}, hidden tabs {hidden_tabs}");
        let desktop = opened_as(cx, patch(), gpui::Decorations::Server);
        let desktop = presses_below_the_band(&desktop, cx);
        let own = opened_as(cx, patch(), own_frame);
        assert!(
            own.bounds(cx, "resize-edge-top").is_some(),
            "{case}: the own frame has its top edge"
        );
        let own = presses_below_the_band(&own, cx);
        assert!(
            own.iter().all(|(_, _, _, resizes)| *resizes == 0),
            "{case}: nothing below the band resizes: {own:?}"
        );
        assert_eq!(
            own, desktop,
            "{case}: the own frame leaves every press below its band as it was"
        );
        assert!(
            own.iter().any(|(_, _, drags, _)| *drags > 0),
            "{case}: the top of the window still moves it: {own:?}"
        );
    }
}

#[derive(Clone, Copy, Debug)]
enum AddressSurface {
    ToolbarField,
    HorizontalTabs,
    CompactToolbar,
    SidebarField,
    FloatingSidebar,
}

impl AddressSurface {
    const ALL: [AddressSurface; 5] = [
        AddressSurface::ToolbarField,
        AddressSurface::HorizontalTabs,
        AddressSurface::CompactToolbar,
        AddressSurface::SidebarField,
        AddressSurface::FloatingSidebar,
    ];

    fn selector(self) -> &'static str {
        match self {
            AddressSurface::ToolbarField
            | AddressSurface::HorizontalTabs
            | AddressSurface::CompactToolbar => "url-field",
            AddressSurface::SidebarField | AddressSurface::FloatingSidebar => "arc-address",
        }
    }

    fn open(self, cx: &mut TestAppContext) -> Browser {
        let browser = Browser::open(cx);
        let _tab = browser.new_tab(cx, "https://example.com");
        let patch = match self {
            AddressSurface::ToolbarField => SettingsPatch::new().set("addressBar", "toolbar"),
            AddressSurface::HorizontalTabs => {
                browser.set_tab_layout(cx, ardia_state::model::TabLayout::Top);
                SettingsPatch::new()
            }
            AddressSurface::SidebarField | AddressSurface::FloatingSidebar => {
                SettingsPatch::new().set("addressBar", "sidebar")
            }
            AddressSurface::CompactToolbar => SettingsPatch::new()
                .set("addressBar", "toolbar")
                .set("compactToolbar", true),
        };
        configure(&browser, cx, patch);
        if matches!(self, AddressSurface::FloatingSidebar) {
            super::support::float_the_sidebar(&browser, cx);
        }
        browser
    }

    fn field(self, browser: &Browser, cx: &mut TestAppContext) -> gpui::Bounds<gpui::Pixels> {
        let field = browser
            .bounds(cx, self.selector())
            .unwrap_or_else(|| panic!("{self:?}: {} is drawn", self.selector()));
        assert!(
            f32::from(field.size.width) > 2.0 * DRAG_TRAVEL,
            "{self:?}: the field is wide enough to keep the release on it: {field:?}"
        );
        field
    }
}

fn grab(field: gpui::Bounds<gpui::Pixels>) -> gpui::Point<gpui::Pixels> {
    point(
        field.origin.x + field.size.width * 0.4,
        field.origin.y + field.size.height / 2.0,
    )
}

fn main_bar_open(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.view(cx, |view| view.panel().is_open())
}

#[gpui::test]
fn dragging_every_main_window_address_field_moves_the_window_without_opening_the_bar(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("frame-drag-main-address-drag");
    for surface in AddressSurface::ALL {
        let browser = surface.open(cx);
        let from = grab(surface.field(&browser, cx));
        let _ = sharing.taken("window_drags_native");
        let mut visual = browser.visual(cx);

        visual.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::none());
        assert_eq!(
            sharing.taken("window_drags_native"),
            0,
            "{surface:?}: a press alone must wait so a click still reaches the field"
        );
        travel(&mut visual, from, DRAG_TRAVEL / 4.0);
        travel(&mut visual, from, DRAG_TRAVEL / 2.0);
        travel(&mut visual, from, DRAG_TRAVEL);
        visual.simulate_mouse_up(
            from + point(px(DRAG_TRAVEL), px(0.0)),
            MouseButton::Left,
            gpui::Modifiers::none(),
        );
        visual.run_until_parked();

        assert_eq!(
            sharing.taken("window_drags_native"),
            1,
            "{surface:?}: moving past the slop with the button held starts one native window drag"
        );
        assert!(
            !main_bar_open(&browser, cx),
            "{surface:?}: the release that ends a drag is not a click on the address"
        );
    }
}

#[gpui::test]
fn a_drag_that_swallows_the_address_click_always_starts_the_window_move_at_80_percent(
    cx: &mut TestAppContext,
) {
    struct ResetScale(f32);
    impl Drop for ResetScale {
        fn drop(&mut self) {
            crate::scale::set(self.0);
        }
    }
    let _reset = ResetScale(crate::scale::current());
    const WOBBLE: f32 = 5.0;
    for surface in AddressSurface::ALL {
        let browser = surface.open(cx);
        configure(
            &browser,
            cx,
            SettingsPatch::new().set("interfaceScale", 0.8),
        );
        assert_eq!(crate::scale::current(), 0.8);
        let from = grab(surface.field(&browser, cx));
        let mut visual = browser.visual(cx);
        let _ = visual.take_window_moves();

        visual.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::none());
        assert!(
            visual.take_window_moves().is_empty(),
            "{surface:?}: a press alone asks for no move"
        );
        travel(&mut visual, from, WOBBLE);
        visual.simulate_mouse_up(
            from + point(px(WOBBLE), px(0.0)),
            MouseButton::Left,
            gpui::Modifiers::none(),
        );
        visual.run_until_parked();

        assert!(
            !main_bar_open(&browser, cx),
            "{surface:?}: a {WOBBLE} px wobble is past the slop at 80%, so the release is not a click"
        );
        assert_eq!(
            visual.take_window_moves(),
            vec![gpui::WindowMoveRequest::Held],
            "{surface:?}: once the click is swallowed the window must move, so the request bypasses the platform's own press gate"
        );
    }
}

#[gpui::test]
fn a_click_on_every_main_window_address_field_with_jitter_still_opens_the_bar(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("frame-drag-main-address-click");
    for surface in AddressSurface::ALL {
        let browser = surface.open(cx);
        let from = grab(surface.field(&browser, cx));
        let _ = sharing.taken("window_drags_native");
        let mut visual = browser.visual(cx);

        visual.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::none());
        travel(&mut visual, from, SLOP_JITTER);
        visual.simulate_mouse_up(
            from + point(px(SLOP_JITTER), px(0.0)),
            MouseButton::Left,
            gpui::Modifiers::none(),
        );
        visual.run_until_parked();

        assert_eq!(
            sharing.taken("window_drags_native"),
            0,
            "{surface:?}: jitter inside the slop is still a click"
        );
        assert!(
            main_bar_open(&browser, cx),
            "{surface:?}: a click on the address opens the command bar"
        );
    }
}

#[gpui::test]
fn dragging_the_address_field_of_a_full_screen_window_still_opens_the_bar_on_release(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("frame-drag-main-address-full-screen");
    for surface in [AddressSurface::ToolbarField, AddressSurface::SidebarField] {
        let browser = surface.open(cx);
        browser.update(cx, |_, window, _| window.toggle_fullscreen());
        browser.redraw(cx);
        let from = grab(surface.field(&browser, cx));
        let _ = sharing.taken("window_drags_native");
        let mut visual = browser.visual(cx);

        visual.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::none());
        travel(&mut visual, from, DRAG_TRAVEL / 2.0);
        travel(&mut visual, from, DRAG_TRAVEL);
        visual.simulate_mouse_up(
            from + point(px(DRAG_TRAVEL), px(0.0)),
            MouseButton::Left,
            gpui::Modifiers::none(),
        );
        visual.run_until_parked();

        assert_eq!(
            sharing.taken("window_drags_native"),
            0,
            "{surface:?}: a full-screen window has nowhere to move"
        );
        assert!(
            main_bar_open(&browser, cx),
            "{surface:?}: with no window move, a release on the field is a click on it"
        );
    }
}

#[gpui::test]
fn dragging_from_a_button_inside_the_address_field_never_moves_the_window(cx: &mut TestAppContext) {
    let sharing = sharing_on("frame-drag-main-address-buttons");
    let toolbar: &[&'static str] = &["url-bookmark", "url-site-controls", "url-split"];
    let sidebar: &[&'static str] = &["field-bookmark", "field-site"];
    for (placement, buttons) in [("toolbar", toolbar), ("sidebar", sidebar)] {
        let browser = Browser::open(cx);
        let _tab = browser.new_tab(cx, "https://example.com");
        configure(
            &browser,
            cx,
            SettingsPatch::new()
                .set("addressBar", placement)
                .set("addressBarButtons", "always")
                .set("addressBarAction", "bookmark"),
        );
        for &button in buttons {
            let from = browser
                .bounds(cx, button)
                .unwrap_or_else(|| panic!("{placement}: {button} is drawn"))
                .center();
            let _ = sharing.taken("window_drags_native");
            let mut visual = browser.visual(cx);
            visual.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::none());
            travel(&mut visual, from, DRAG_TRAVEL / 2.0);
            travel(&mut visual, from, DRAG_TRAVEL);
            visual.simulate_mouse_up(
                from + point(px(DRAG_TRAVEL), px(0.0)),
                MouseButton::Left,
                gpui::Modifiers::none(),
            );
            visual.run_until_parked();
            assert_eq!(
                sharing.taken("window_drags_native"),
                0,
                "{placement}: dragging from {button} keeps the window still"
            );
            assert!(
                !main_bar_open(&browser, cx),
                "{placement}: {button} is not a click on the address"
            );
        }
    }
}

#[gpui::test]
fn a_main_window_address_press_released_off_the_field_does_not_lend_its_origin_to_the_next_press(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("frame-drag-main-address-stale");
    for surface in [AddressSurface::ToolbarField, AddressSurface::SidebarField] {
        let browser = surface.open(cx);
        let field = surface.field(&browser, cx);
        let card = browser.drawn(cx, "content-card");
        let _ = sharing.taken("window_drags_native");
        let mut visual = browser.visual(cx);

        let on_edge = point(grab(field).x, field.bottom() - px(1.0));
        let just_off = on_edge + point(px(0.0), px(SLOP_JITTER));
        visual.simulate_mouse_down(on_edge, MouseButton::Left, gpui::Modifiers::none());
        visual.simulate_mouse_move(just_off, MouseButton::Left, gpui::Modifiers::none());
        visual.simulate_mouse_up(just_off, MouseButton::Left, gpui::Modifiers::none());
        visual.run_until_parked();
        assert!(
            !main_bar_open(&browser, cx),
            "{surface:?}: a release outside the field is not a click on it"
        );

        let on_card = card.center();
        visual.simulate_mouse_down(on_card, MouseButton::Left, gpui::Modifiers::none());
        travel(&mut visual, on_card, 1.0);
        visual.simulate_mouse_up(
            on_card + point(px(1.0), px(0.0)),
            MouseButton::Left,
            gpui::Modifiers::none(),
        );
        visual.run_until_parked();
        assert_eq!(
            sharing.taken("window_drags_native"),
            0,
            "{surface:?}: a press on the page measures from where it began"
        );

        visual.simulate_mouse_down(on_card, MouseButton::Left, gpui::Modifiers::none());
        visual.simulate_mouse_move(grab(field), MouseButton::Left, gpui::Modifiers::none());
        visual.simulate_mouse_up(grab(field), MouseButton::Left, gpui::Modifiers::none());
        visual.run_until_parked();
        assert_eq!(
            sharing.taken("window_drags_native"),
            0,
            "{surface:?}: a press on the page that crosses the address field is not a field drag"
        );
    }
}

fn press_then_drag_elsewhere_without_a_release(
    visual: &mut VisualTestContext,
    field: gpui::Bounds<gpui::Pixels>,
    elsewhere: gpui::Point<gpui::Pixels>,
) {
    visual.simulate_mouse_down(grab(field), MouseButton::Left, gpui::Modifiers::none());
    visual.simulate_mouse_down(elsewhere, MouseButton::Left, gpui::Modifiers::none());
    travel(visual, elsewhere, DRAG_TRAVEL / 2.0);
    travel(visual, elsewhere, DRAG_TRAVEL);
    visual.simulate_mouse_up(
        elsewhere + point(px(DRAG_TRAVEL), px(0.0)),
        MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
}

#[gpui::test]
fn an_address_press_whose_release_was_lost_never_moves_the_window_from_a_later_press(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("frame-drag-address-lost-release");
    for surface in [AddressSurface::ToolbarField, AddressSurface::SidebarField] {
        let browser = surface.open(cx);
        let field = surface.field(&browser, cx);
        let card = browser.drawn(cx, "content-card");
        let _ = sharing.taken("window_drags_native");
        let mut visual = browser.visual(cx);
        press_then_drag_elsewhere_without_a_release(&mut visual, field, card.center());
        assert_eq!(
            sharing.taken("window_drags_native"),
            0,
            "{surface:?}: a newer press elsewhere retires the address press"
        );
    }

    let handle = open_little_ardia(cx);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let field = address_field(&mut visual);
    let card = visual
        .debug_bounds("little-ardia-card")
        .expect("the page card is drawn");
    let _ = sharing.taken("window_drags_native");
    press_then_drag_elsewhere_without_a_release(&mut visual, field, card.center());
    assert_eq!(
        sharing.taken("window_drags_native"),
        0,
        "Little Ardia: a newer press elsewhere retires the address press"
    );
}

#[gpui::test]
fn side_panel_slide_preserves_native_width_inside_linux_frame(cx: &mut TestAppContext) {
    let _linux = DrawnAsLinux::on();
    let _clock = super::support::SteppedClock::start();
    for (frame, scale) in [(0, 2.0), (0, 1.5), (8, 1.5)] {
        let browser = opened_as(
            cx,
            SettingsPatch::new()
                .set("tabLayout", "top")
                .set("pageFrame", frame),
            gpui::Decorations::Client {
                tiling: gpui::Tiling::default(),
            },
        );
        cx.simulate_window_scale_factor_change(browser.handle.into(), scale);
        browser.host.set_native_views(
            browser.active(),
            Some(super::support::handle_of(0x4500_0500)),
            None,
        );
        let sample = |cx: &mut TestAppContext| {
            browser.redraw(cx);
            browser.update(cx, |_, window, _| {
                let area = window.native_view_area().expect("rounded client frame");
                let scene = window.rendered_scene().flatten_groups();
                let page = scene.attached_native_views().next().expect("native page");
                let visible = page.bounds.intersect(&page.content_mask.bounds);
                let edge = |x| window.pixel_snap(x).scale(scale).0.round();
                assert!(visible.left().0 >= edge(area.left()));
                assert!(visible.right().0 <= edge(area.right()));
                page.layout_size.width.0
            })
        };
        let closed = sample(cx);
        for open in [true, false] {
            super::interactive_motion::set_side_panel_open(&browser, open);
            let _ = sample(cx);
            for ms in [16, 40, 60] {
                crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(ms));
                assert_eq!(
                    sample(cx),
                    closed,
                    "frame={frame} scale={scale} open={open}"
                );
            }
            crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(60));
            let settled = sample(cx);
            assert!(if open {
                settled < closed
            } else {
                settled == closed
            });
        }
        browser.update(cx, |_, window, _| window.remove_window());
    }
}
