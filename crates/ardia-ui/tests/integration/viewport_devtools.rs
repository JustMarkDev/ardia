use ardia_engine::{DevToolsLayout, Rect};
use ardia_state::windows::WindowKind;
use ardia_ui::chrome_slots::{self, Composition, Contribution, SlotId};
use ardia_ui::window::viewports::tab_viewport;
use gpui::InteractiveElement;
use gpui::IntoElement;
use gpui::ParentElement;
use gpui::Styled;
use gpui::{Bounds, Pixels, TestAppContext, div, px};

use crate::common::{Opened, handle_of, owner_of};

const PAGE_A: usize = 0x1000;
const PAGE_B: usize = 0x2000;
const DEVTOOLS_B: usize = 0x3000;
const SLACK: f32 = 0.5;

fn open(cx: &mut TestAppContext) -> Opened {
    Opened::launch(
        cx,
        WindowKind::Main,
        "https://example.com/docs/start",
        |host| host.enable_page_slots(),
    )
}

fn edges(bounds: Bounds<Pixels>) -> [f32; 4] {
    [
        f32::from(bounds.left()),
        f32::from(bounds.top()),
        f32::from(bounds.right()),
        f32::from(bounds.bottom()),
    ]
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= SLACK
}

fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    let [il, it, ir, ib] = edges(inner);
    let [ol, ot, or, ob] = edges(outer);
    il >= ol - SLACK && it >= ot - SLACK && ir <= or + SLACK && ib <= ob + SLACK
}

fn size_of(bounds: Bounds<Pixels>) -> (f64, f64) {
    (
        f64::from(f32::from(bounds.size.width)),
        f64::from(f32::from(bounds.size.height)),
    )
}

fn right_docked(viewport: Bounds<Pixels>) -> DevToolsLayout {
    let (w, h) = size_of(viewport);
    let page = (w * 0.6).floor();
    DevToolsLayout {
        page: Rect::new(0.0, 0.0, page, h),
        devtools: Rect::new(page, 0.0, w - page, h),
    }
}

fn bottom_docked(viewport: Bounds<Pixels>) -> DevToolsLayout {
    let (w, h) = size_of(viewport);
    let page = (h * 0.55).floor();
    DevToolsLayout {
        page: Rect::new(0.0, 0.0, w, page),
        devtools: Rect::new(0.0, page, w, h - page),
    }
}

#[gpui::test]
fn docked_devtools_split_their_own_tiled_viewport_side_and_bottom_and_close_cleanly(
    cx: &mut TestAppContext,
) {
    let opened = open(cx);
    let first = opened.active();
    let second = opened.new_tab(cx, "https://example.com/second");
    opened
        .host
        .set_native_views(first.clone(), Some(handle_of(PAGE_A)), None);
    opened.host.set_native_views(
        second.clone(),
        Some(handle_of(PAGE_B)),
        Some(handle_of(DEVTOOLS_B)),
    );
    let (a, b) = (first.clone(), second.clone());
    let root = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "tiling",
                SlotId::WindowRoot,
                Composition::Replace,
                move |_, _| {
                    div()
                        .size_full()
                        .flex()
                        .flex_row()
                        .child(
                            div()
                                .debug_selector(|| "tile-left".to_owned())
                                .w(px(320.0))
                                .h_full()
                                .child(tab_viewport(a.clone()).radius(8.0)),
                        )
                        .child(
                            div()
                                .debug_selector(|| "tile-right".to_owned())
                                .w(px(480.0))
                                .h_full()
                                .child(tab_viewport(b.clone()).radius(8.0)),
                        )
                        .into_any_element()
                },
            ),
            cx,
        )
    });
    opened.settle(cx);
    let me = opened.handle.window_id();
    let left_selector = format!("tab-viewport:{first}");
    let right_selector = format!("tab-viewport:{second}");
    let page_selector = format!("viewport-page:{second}");
    let devtools_selector = format!("viewport-devtools:{second}");
    let left = opened.bounds(cx, &left_selector).expect("first viewport");
    let right = opened.bounds(cx, &right_selector).expect("second viewport");
    assert!(f32::from(right.left()) >= f32::from(left.right()) - SLACK);
    assert_eq!(owner_of(cx, PAGE_A), Some(me));
    assert_eq!(owner_of(cx, PAGE_B), Some(me));
    assert_eq!(
        owner_of(cx, DEVTOOLS_B),
        None,
        "DevTools with no docked layout stay detached"
    );
    assert!(opened.bounds(cx, &devtools_selector).is_none());

    opened
        .host
        .set_devtools_layout(second.clone(), Some(right_docked(right)));
    opened.settle(cx);
    assert_eq!(owner_of(cx, DEVTOOLS_B), Some(me));
    let page = opened.bounds(cx, &page_selector).expect("a page pane");
    let devtools = opened
        .bounds(cx, &devtools_selector)
        .expect("a DevTools pane");
    assert!(inside(page, right), "{page:?} sits in {right:?}");
    assert!(inside(devtools, right), "{devtools:?} sits in {right:?}");
    let [pl, pt, pr, pb] = edges(page);
    let [dl, dt, dr, db] = edges(devtools);
    let [vl, vt, vr, vb] = edges(right);
    assert!(near(pl, vl) && near(pr, dl) && near(dr, vr), "side by side");
    assert!(near(pt, vt) && near(pb, vb) && near(dt, vt) && near(db, vb));
    assert!(pr - pl > dr - dl, "the page keeps the larger share");
    assert_eq!(
        opened.bounds(cx, &left_selector),
        Some(left),
        "the other tile is untouched"
    );
    assert!(
        opened
            .bounds(cx, &format!("viewport-page:{first}"))
            .is_none()
    );

    opened
        .host
        .set_devtools_layout(second.clone(), Some(bottom_docked(right)));
    opened.settle(cx);
    let page = opened.bounds(cx, &page_selector).expect("a page pane");
    let devtools = opened
        .bounds(cx, &devtools_selector)
        .expect("a DevTools pane");
    let [pl, pt, pr, pb] = edges(page);
    let [dl, dt, dr, db] = edges(devtools);
    assert!(near(pt, vt) && near(pb, dt) && near(db, vb), "stacked");
    assert!(near(pl, vl) && near(pr, vr) && near(dl, vl) && near(dr, vr));
    assert_eq!(opened.bounds(cx, &left_selector), Some(left));

    opened
        .host
        .set_native_views(second.clone(), Some(handle_of(PAGE_B)), None);
    opened.host.set_devtools_layout(second, None);
    opened.settle(cx);
    assert!(opened.bounds(cx, &devtools_selector).is_none());
    assert!(opened.bounds(cx, &page_selector).is_none());
    assert_eq!(owner_of(cx, DEVTOOLS_B), None, "closed DevTools detach");
    assert_eq!(owner_of(cx, PAGE_B), Some(me));
    assert_eq!(opened.bounds(cx, &right_selector), Some(right));
    assert_eq!(opened.bounds(cx, &left_selector), Some(left));

    cx.update(|cx| assert!(root.dispose(cx)));
    opened.settle(cx);
    assert!(opened.bounds(cx, &right_selector).is_none());
}
