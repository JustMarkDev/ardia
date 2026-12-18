use std::cell::RefCell;
use std::collections::HashMap;

use ardia_engine::DevToolsLayout;
use ardia_state::TabId;
use gpui::{
    AnyElement, Bounds, IntoElement, NativeView, ParentElement, Pixels, SharedString, Styled, div,
    point, prelude::*, px, size,
};

use crate::content::web_slot::PageSlots;

#[derive(Clone)]
pub(crate) struct Docked {
    pub view: NativeView,
    pub layout: DevToolsLayout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockedEdge {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Split {
    pub page: Bounds<Pixels>,
    pub devtools: Bounds<Pixels>,
    pub edge: DockedEdge,
}

thread_local! {
    static DOCKED: RefCell<HashMap<gpui::WindowId, HashMap<TabId, Docked>>> =
        RefCell::new(HashMap::new());
}

pub(crate) fn publish(window: gpui::WindowId, docked: HashMap<TabId, Docked>) {
    DOCKED.with_borrow_mut(|all| {
        if docked.is_empty() {
            all.remove(&window);
        } else {
            all.insert(window, docked);
        }
    });
}

pub(crate) fn docked(window: gpui::WindowId, tab: &TabId) -> Option<Docked> {
    DOCKED.with_borrow(|all| all.get(&window).and_then(|tabs| tabs.get(tab)).cloned())
}

pub(crate) fn forget(window: gpui::WindowId) {
    DOCKED.with_borrow_mut(|all| all.remove(&window));
}

pub fn container_of(bounds: Bounds<Pixels>) -> [f32; 2] {
    [f32::from(bounds.size.width), f32::from(bounds.size.height)]
}

fn usable(value: f32) -> bool {
    value.is_finite() && value > 0.0
}

fn clamped(rect: ardia_engine::Rect, container: [f32; 2]) -> Option<Bounds<Pixels>> {
    let [width, height] = container;
    let values = [rect.x, rect.y, rect.width, rect.height].map(|value| value as f32);
    if values.iter().any(|value| !value.is_finite()) || values[2] <= 0.0 || values[3] <= 0.0 {
        return None;
    }
    let left = values[0].clamp(0.0, width);
    let top = values[1].clamp(0.0, height);
    let right = (values[0] + values[2]).clamp(left, width);
    let bottom = (values[1] + values[3]).clamp(top, height);
    Some(Bounds::new(
        point(px(left), px(top)),
        size(px(right - left), px(bottom - top)),
    ))
}

fn centre(bounds: Bounds<Pixels>) -> [f32; 2] {
    [
        f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2.0,
        f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.0,
    ]
}

fn edge_of(devtools: Bounds<Pixels>, container: [f32; 2]) -> DockedEdge {
    let [x, y] = centre(devtools);
    let across = (x - container[0] / 2.0) / container[0];
    let down = (y - container[1] / 2.0) / container[1];
    if across.abs() >= down.abs() {
        if across >= 0.0 {
            DockedEdge::Right
        } else {
            DockedEdge::Left
        }
    } else if down >= 0.0 {
        DockedEdge::Bottom
    } else {
        DockedEdge::Top
    }
}

fn empty(bounds: Bounds<Pixels>) -> bool {
    f32::from(bounds.size.width) <= 0.0 || f32::from(bounds.size.height) <= 0.0
}

pub fn split(container: [f32; 2], layout: Option<DevToolsLayout>) -> Option<Split> {
    if !(usable(container[0]) && usable(container[1])) {
        return None;
    }
    let layout = layout?;
    let devtools = clamped(layout.devtools, container).filter(|rect| !empty(*rect))?;
    let page = clamped(layout.page, container)
        .unwrap_or(Bounds::new(point(px(0.0), px(0.0)), size(px(0.0), px(0.0))));
    Some(Split {
        page,
        devtools,
        edge: edge_of(devtools, container),
    })
}

pub(crate) fn docked_split(
    window: gpui::WindowId,
    tab: &TabId,
    measured: Option<Bounds<Pixels>>,
) -> Option<(Docked, Split)> {
    let docked = docked(window, tab)?;
    let split = split(container_of(measured?), Some(docked.layout))?;
    Some((docked, split))
}

fn pane(name: &str, tab: &TabId, rect: Bounds<Pixels>) -> gpui::Stateful<gpui::Div> {
    let selector = format!("{name}:{tab}");
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .absolute()
        .left(rect.origin.x)
        .top(rect.origin.y)
        .w(rect.size.width)
        .h(rect.size.height)
        .overflow_hidden()
}

pub(crate) fn panes(
    tab: &TabId,
    page: Option<NativeView>,
    docked: Docked,
    split: Split,
    slots: Option<PageSlots>,
) -> AnyElement {
    div()
        .size_full()
        .relative()
        .child(
            pane("viewport-devtools", tab, split.devtools).child(
                div()
                    .size_full()
                    .key_context(crate::keybindings::DEVTOOLS_CONTEXT)
                    .child(docked.view),
            ),
        )
        .child(
            pane("viewport-page", tab, split.page)
                .when_some(slots, |pane, slots| pane.child(slots.measure(tab)))
                .when_some(page, |pane, view| pane.child(div().size_full().child(view))),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_engine::Rect;

    fn layout(page: Rect, devtools: Rect) -> Option<DevToolsLayout> {
        Some(DevToolsLayout { devtools, page })
    }

    fn edges(bounds: Bounds<Pixels>) -> [f32; 4] {
        [
            f32::from(bounds.left()),
            f32::from(bounds.top()),
            f32::from(bounds.right()),
            f32::from(bounds.bottom()),
        ]
    }

    #[test]
    fn a_right_docked_layout_splits_a_tiled_pane_side_by_side() {
        let found = split(
            [640.0, 480.0],
            layout(
                Rect::new(0.0, 0.0, 400.0, 480.0),
                Rect::new(400.0, 0.0, 240.0, 480.0),
            ),
        )
        .expect("a split");
        assert_eq!(found.edge, DockedEdge::Right);
        assert_eq!(edges(found.page), [0.0, 0.0, 400.0, 480.0]);
        assert_eq!(edges(found.devtools), [400.0, 0.0, 640.0, 480.0]);
    }

    #[test]
    fn a_bottom_docked_layout_splits_a_fractional_pane_top_to_bottom() {
        let found = split(
            [413.5, 300.25],
            layout(
                Rect::new(0.0, 0.0, 413.5, 180.25),
                Rect::new(0.0, 180.25, 413.5, 120.0),
            ),
        )
        .expect("a split");
        assert_eq!(found.edge, DockedEdge::Bottom);
        assert_eq!(edges(found.page), [0.0, 0.0, 413.5, 180.25]);
        assert_eq!(edges(found.devtools), [0.0, 180.25, 413.5, 300.25]);
    }

    #[test]
    fn a_left_docked_layout_keeps_the_page_on_the_right() {
        let found = split(
            [413.5, 300.25],
            layout(
                Rect::new(160.0, 0.0, 253.5, 300.25),
                Rect::new(0.0, 0.0, 160.0, 300.25),
            ),
        )
        .expect("a split");
        assert_eq!(found.edge, DockedEdge::Left);
        assert_eq!(edges(found.devtools), [0.0, 0.0, 160.0, 300.25]);
        assert_eq!(edges(found.page), [160.0, 0.0, 413.5, 300.25]);
    }

    #[test]
    fn a_top_docked_layout_is_told_apart_from_a_bottom_one() {
        let found = split(
            [640.0, 480.0],
            layout(
                Rect::new(0.0, 200.0, 640.0, 280.0),
                Rect::new(0.0, 0.0, 640.0, 200.0),
            ),
        )
        .expect("a split");
        assert_eq!(found.edge, DockedEdge::Top);
    }

    #[test]
    fn garbage_layouts_and_containers_give_no_split() {
        let fine = layout(
            Rect::new(0.0, 0.0, 400.0, 480.0),
            Rect::new(400.0, 0.0, 240.0, 480.0),
        );
        assert_eq!(split([640.0, 480.0], None), None);
        for container in [
            [0.0, 480.0],
            [640.0, -1.0],
            [f32::NAN, 480.0],
            [640.0, f32::INFINITY],
        ] {
            assert_eq!(split(container, fine), None, "{container:?}");
        }
        for devtools in [
            Rect::new(400.0, 0.0, 0.0, 480.0),
            Rect::new(400.0, 0.0, 240.0, -5.0),
            Rect::new(f64::NAN, 0.0, 240.0, 480.0),
            Rect::new(400.0, 0.0, f64::INFINITY, 480.0),
            Rect::new(700.0, 0.0, 240.0, 480.0),
        ] {
            assert_eq!(
                split(
                    [640.0, 480.0],
                    layout(Rect::new(0.0, 0.0, 400.0, 480.0), devtools)
                ),
                None,
                "{devtools:?}"
            );
        }
    }

    #[test]
    fn rects_reaching_past_the_container_are_clamped_inside_it() {
        let found = split(
            [413.5, 300.25],
            layout(
                Rect::new(-20.0, -10.0, 300.0, 400.0),
                Rect::new(280.0, 0.0, 500.0, 900.0),
            ),
        )
        .expect("a split");
        assert_eq!(found.edge, DockedEdge::Right);
        assert_eq!(edges(found.devtools), [280.0, 0.0, 413.5, 300.25]);
        assert_eq!(edges(found.page), [0.0, 0.0, 280.0, 300.25]);
        let page = split(
            [640.0, 480.0],
            layout(
                Rect::new(0.0, 0.0, f64::NAN, 480.0),
                Rect::new(400.0, 0.0, 240.0, 480.0),
            ),
        )
        .expect("devtools still dock")
        .page;
        assert_eq!(edges(page), [0.0, 0.0, 0.0, 0.0]);
    }
}
