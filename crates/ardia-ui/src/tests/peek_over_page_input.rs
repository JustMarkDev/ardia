use std::time::Duration;

use gpui::{Bounds, Modifiers, Pixels, Point, TestAppContext, point, px};

use super::support::{Browser, peeking};

const FRAME: Duration = Duration::from_millis(16);

struct InputRegionPointer {
    on_window: bool,
    leaves: Vec<Point<Pixels>>,
}

impl InputRegionPointer {
    fn new() -> Self {
        InputRegionPointer {
            on_window: false,
            leaves: Vec::new(),
        }
    }

    fn move_to(&mut self, browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) {
        let window_takes = window_takes(browser, cx, at);
        let mut visual = browser.visual(cx);
        if window_takes {
            visual.simulate_mouse_move(at, None, Modifiers::none());
            self.on_window = true;
        } else if self.on_window {
            visual.simulate_event(gpui::MouseExitEvent {
                position: at,
                ..Default::default()
            });
            self.on_window = false;
            self.leaves.push(at);
        }
        visual.run_until_parked();
    }
}

fn window_takes(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) -> bool {
    browser.update(cx, |_, window, _| {
        !window.native_view_input_region_takes(at)
    })
}

fn step(browser: &Browser, cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::advance(FRAME);
    cx.executor().advance_clock(FRAME);
    browser.redraw(cx);
}

fn window_size(browser: &Browser, cx: &mut TestAppContext) -> (f32, f32) {
    browser.update(cx, |_, window, _| {
        let size = window.viewport_size();
        (f32::from(size.width), f32::from(size.height))
    })
}

fn compact_over_a_page(
    cx: &mut TestAppContext,
    side: &str,
    page_frame: u32,
    address_bar: &str,
) -> Browser {
    let browser = Browser::open(cx);
    browser.host.set_native_views(
        browser.active(),
        Some(ardia_engine::NativeViewHandle(
            0x4200_8098 as *mut std::ffi::c_void,
        )),
        None,
    );
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new()
            .set("pageFrame", page_frame)
            .set("sidebarSide", side)
            .set("addressBar", address_bar),
    );
    browser.redraw(cx);
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "sidebar").is_none(),
        "the sidebar is hidden"
    );
    assert!(!peeking(&browser));
    browser
}

fn samples(panel: Bounds<Pixels>, width: f32) -> Vec<(&'static str, Point<Pixels>)> {
    let left = f32::from(panel.origin.x).max(0.0);
    let right = f32::from(panel.origin.x + panel.size.width).min(width);
    let top = f32::from(panel.origin.y);
    let bottom = f32::from(panel.origin.y + panel.size.height);
    if right - left < 1.0 {
        return Vec::new();
    }
    let inner_left = left + 0.5;
    let inner_right = right - 0.5;
    let middle_x = (left + right) / 2.0;
    let middle_y = (top + bottom) / 2.0;
    vec![
        ("top-left corner", point(px(inner_left), px(top + 0.5))),
        ("top-right corner", point(px(inner_right), px(top + 0.5))),
        ("header", point(px(middle_x), px(top + 12.0))),
        ("rows", point(px(middle_x), px(top + 120.0))),
        ("dead space", point(px(middle_x), px(middle_y))),
        ("leading edge", point(px(inner_left), px(middle_y))),
        ("trailing edge", point(px(inner_right), px(middle_y))),
        ("footer", point(px(middle_x), px(bottom - 12.0))),
        (
            "bottom-left corner",
            point(px(inner_left), px(bottom - 0.5)),
        ),
        (
            "bottom-right corner",
            point(px(inner_right), px(bottom - 0.5)),
        ),
    ]
}

fn assert_window_keeps(
    browser: &Browser,
    cx: &mut TestAppContext,
    case: &str,
    points: &[(&'static str, Point<Pixels>)],
) {
    for (part, at) in points {
        assert!(
            window_takes(browser, cx, *at),
            "{case}: the page under the peeked sidebar takes the pointer at its {part} {at:?}, so a \
             compositor sends the window wl_pointer.leave and the sidebar hides"
        );
    }
}

fn the_peeked_sidebar_keeps_the_pointer_over_a_page(
    cx: &mut TestAppContext,
    side: &str,
    page_frame: u32,
    address_bar: &str,
) {
    let browser = compact_over_a_page(cx, side, page_frame, address_bar);
    let trailing = side == "right";
    let (width, height) = window_size(&browser, cx);
    let page = browser.drawn(cx, "page").center();
    let edge_x = if trailing { width - 1.0 } else { 1.0 };
    let edge = point(px(edge_x), page.y);
    let case = format!("{side} sidebar, page frame {page_frame}, address bar in the {address_bar}");
    assert!(
        !window_takes(&browser, cx, page),
        "{case}: the page takes the pointer where nothing covers it"
    );

    let bottom_frame = point(page.x, px(height - 0.5));
    assert!(
        window_takes(&browser, cx, bottom_frame),
        "{case}: the window takes the pointer on its frame"
    );

    crate::sidebar::motion_clock::step_by_hand();
    let mut pointer = InputRegionPointer::new();
    pointer.move_to(&browser, cx, bottom_frame);
    pointer.move_to(&browser, cx, page);
    pointer.leaves.clear();
    pointer.move_to(&browser, cx, edge);
    assert!(
        pointer.on_window,
        "{case}: the window takes the pointer at its edge"
    );
    assert!(peeking(&browser), "{case}: the edge floats the sidebar out");

    let mut frames = 0;
    let mut panel = None;
    for _ in 0..40 {
        step(&browser, cx);
        frames += 1;
        let Some(now) = browser.bounds(cx, "peek-sidebar") else {
            continue;
        };
        let frame_case = format!("{case}, slide frame {frames}");
        let visible = samples(now, width);
        assert_window_keeps(&browser, cx, &frame_case, &visible);
        let far = if trailing {
            f32::from(now.origin.x).max(0.0) + 4.0
        } else {
            f32::from(now.origin.x + now.size.width).min(width) - 4.0
        };
        let path: Vec<(&'static str, Point<Pixels>)> = (0..)
            .map(|step| step as f32 * 2.0)
            .map(|offset| {
                if trailing {
                    width - 0.5 - offset
                } else {
                    0.5 + offset
                }
            })
            .take_while(|x| if trailing { *x >= far } else { *x <= far })
            .map(|x| ("path in from the edge", point(px(x), page.y)))
            .collect();
        assert_window_keeps(&browser, cx, &frame_case, &path);
        if !visible.is_empty() {
            pointer.move_to(&browser, cx, point(px(far), page.y));
        }
        if panel == Some(now) {
            break;
        }
        panel = Some(now);
    }
    let panel = panel.expect("the sidebar floats out over the page");

    for (_, at) in samples(panel, width) {
        pointer.move_to(&browser, cx, at);
    }
    for _ in 0..30 {
        step(&browser, cx);
    }
    assert!(
        pointer.leaves.is_empty(),
        "{case}: the pointer left the window on its way into the sidebar at {:?}",
        pointer.leaves
    );
    assert!(
        peeking(&browser) && browser.bounds(cx, "peek-sidebar").is_some(),
        "{case}: the peeked sidebar stays out while the pointer rests on it"
    );

    let past = if trailing {
        f32::from(panel.origin.x) - 120.0
    } else {
        f32::from(panel.origin.x + panel.size.width) + 120.0
    };
    pointer.move_to(&browser, cx, point(px(past), page.y));
    assert!(
        !pointer.on_window,
        "{case}: the page past the sidebar takes the pointer"
    );
    for _ in 0..40 {
        step(&browser, cx);
    }
    crate::sidebar::motion_clock::run_freely();
    assert!(
        !peeking(&browser),
        "{case}: leaving the sidebar for the page still lets it close"
    );
}

fn reveal_from_tiled_page(cx: &mut TestAppContext, side: &str, frame: u32) {
    crate::window::caption_buttons::draw_as(Some(ardia_state::shortcuts::Platform::Linux));
    let browser = compact_over_a_page(cx, side, frame, "toolbar");
    cx.simulate_window_decorations_change(
        browser.handle.into(),
        gpui::Decorations::Client {
            tiling: gpui::Tiling::tiled(),
        },
    );
    browser.redraw(cx);
    let (width, _) = window_size(&browser, cx);
    let page = browser.drawn(cx, "page");
    let from_edge = |distance| {
        let x = if side == "right" {
            width - distance
        } else {
            distance
        };
        point(px(x), page.center().y)
    };
    let mut pointer = InputRegionPointer::new();
    pointer.move_to(&browser, cx, point(page.center().x, px(20.0)));
    assert!(pointer.on_window);
    pointer.move_to(&browser, cx, page.center());
    assert!(!pointer.on_window);
    assert!(!window_takes(&browser, cx, from_edge(3.5)));
    assert!(!window_takes(&browser, cx, from_edge(width - 2.5)));
    pointer.move_to(&browser, cx, from_edge(2.5));
    assert!(
        pointer.on_window,
        "{side} reveal strip belongs to the window"
    );
    assert!(peeking(&browser), "{side} sidebar opens from the page");
    crate::window::caption_buttons::draw_as(None);
}

fn reveal_from_windows_page(cx: &mut TestAppContext, side: &str, frame: u32) {
    crate::window::caption_buttons::draw_as(Some(ardia_state::shortcuts::Platform::Windows));
    let browser = compact_over_a_page(cx, side, frame, "toolbar");
    browser.host.enable_page_slots();
    browser.redraw(cx);
    let (width, height) = window_size(&browser, cx);
    let page = browser.drawn(cx, "page");
    let from_edge = |distance| {
        let x = if side == "right" {
            width - distance
        } else {
            distance
        };
        point(px(x), page.center().y)
    };
    let scale = browser.update(cx, |_, window, _| f64::from(window.scale_factor()));
    let band = f64::from(crate::sidebar::edge_peek::reveal_band(false)) * scale;
    let strip_left = if side == "right" {
        f64::from(width) * scale - band
    } else {
        0.0
    };
    let holes = browser.host.measured_page_holes_for(&browser.active());
    assert!(
        holes.iter().any(|hole| {
            (hole.frame.x - strip_left).abs() < 1.0
                && (hole.frame.width - band).abs() < 1.0
                && hole.frame.y <= 1.0
                && hole.frame.y + hole.frame.height >= f64::from(height) * scale - 1.0
        }),
        "{side} reveal strip over a {frame} point frame cuts its band out of the Windows page popup, so \
         Win32 sends the edge moves to the app window: {holes:?}"
    );
    let child_window_at =
        |cx: &mut TestAppContext, at| cx.hit_test_native_view(browser.handle.into(), at);
    assert!(
        child_window_at(cx, page.center()).is_some(),
        "{side} page keeps its middle"
    );
    assert!(
        child_window_at(cx, from_edge(3.5)).is_some(),
        "{side} page keeps the pointer past the reveal strip"
    );
    let edge = from_edge(2.5);
    assert!(child_window_at(cx, edge).is_none());
    let toolbar = point(page.center().x, px(20.0));
    assert!(
        child_window_at(cx, toolbar).is_none(),
        "{side} toolbar belongs to the window"
    );
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(toolbar, None, Modifiers::none());
    visual.simulate_mouse_move(edge, None, Modifiers::none());
    visual.run_until_parked();
    assert!(peeking(&browser), "{side} sidebar opens from the page");
    crate::window::caption_buttons::draw_as(None);
}

#[gpui::test]
fn windows_left_edge_reveals_over_a_frameless_page(cx: &mut TestAppContext) {
    reveal_from_windows_page(cx, "left", 0);
}

#[gpui::test]
fn windows_right_edge_reveals_over_a_one_point_frame(cx: &mut TestAppContext) {
    reveal_from_windows_page(cx, "right", 1);
}

#[gpui::test]
fn the_left_edge_reveals_over_a_frameless_page(cx: &mut TestAppContext) {
    reveal_from_tiled_page(cx, "left", 0);
}

#[gpui::test]
fn the_right_edge_reveals_over_a_one_point_frame(cx: &mut TestAppContext) {
    reveal_from_tiled_page(cx, "right", 1);
}

#[gpui::test]
fn the_peeked_left_sidebar_keeps_the_pointer_over_a_page(cx: &mut TestAppContext) {
    the_peeked_sidebar_keeps_the_pointer_over_a_page(cx, "left", 9, "toolbar");
}

#[gpui::test]
fn the_peeked_right_sidebar_keeps_the_pointer_over_a_page(cx: &mut TestAppContext) {
    the_peeked_sidebar_keeps_the_pointer_over_a_page(cx, "right", 9, "toolbar");
}

#[gpui::test]
fn the_peeked_left_sidebar_keeps_the_pointer_over_a_page_on_a_thin_frame(cx: &mut TestAppContext) {
    the_peeked_sidebar_keeps_the_pointer_over_a_page(cx, "left", 3, "toolbar");
}

#[gpui::test]
fn the_peeked_right_sidebar_keeps_the_pointer_over_a_page_on_a_thin_frame(cx: &mut TestAppContext) {
    the_peeked_sidebar_keeps_the_pointer_over_a_page(cx, "right", 3, "toolbar");
}

#[gpui::test]
fn the_peeked_left_sidebar_with_the_address_field_keeps_the_pointer_over_a_page(
    cx: &mut TestAppContext,
) {
    the_peeked_sidebar_keeps_the_pointer_over_a_page(cx, "left", 9, "sidebar");
}

#[gpui::test]
fn the_peeked_right_sidebar_with_the_address_field_keeps_the_pointer_over_a_page(
    cx: &mut TestAppContext,
) {
    the_peeked_sidebar_keeps_the_pointer_over_a_page(cx, "right", 9, "sidebar");
}
