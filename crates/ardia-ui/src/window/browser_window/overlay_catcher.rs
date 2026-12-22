use std::cell::Cell;

use gpui::{
    App, Bounds, IntoElement, MouseButton, Pixels, Size, Styled, Window, deferred, div, point,
    prelude::*,
};

use crate::msg::{Emit, Msg};

thread_local! {
    static PRESSING_OUTSIDE: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn pressing_outside() -> bool {
    PRESSING_OUTSIDE.with(Cell::get)
}

fn close_on_press(emit: &Emit, window: &mut Window, cx: &mut App) {
    PRESSING_OUTSIDE.with(|pressing| pressing.set(true));
    emit.send(Msg::CloseOverlays, window, cx);
    PRESSING_OUTSIDE.with(|pressing| pressing.set(false));
}

pub(super) struct OverlayCatcher {
    pub(super) emit: Emit,
    pub(super) occludes: bool,
    pub(super) closes_popover: bool,
    pub(super) viewport: Size<Pixels>,
    pub(super) toolbar_controls: Vec<Bounds<Pixels>>,
}

fn subtract(area: Bounds<Pixels>, opening: &Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
    if !area.intersects(opening) {
        return vec![area];
    }
    let hole = area.intersect(opening);
    let middle_left = point(area.left(), hole.top());
    let middle_right = point(area.right(), hole.bottom());
    [
        Bounds::from_corners(area.origin, point(area.right(), hole.top())),
        Bounds::from_corners(middle_left, point(hole.left(), hole.bottom())),
        Bounds::from_corners(point(hole.right(), hole.top()), middle_right),
        Bounds::from_corners(point(area.left(), hole.bottom()), area.bottom_right()),
    ]
    .into_iter()
    .filter(|bounds| !bounds.is_empty())
    .collect()
}

impl OverlayCatcher {
    pub(super) fn render(self) -> impl IntoElement {
        let Self {
            emit,
            occludes,
            closes_popover,
            viewport,
            toolbar_controls,
        } = self;
        let surface = |id: gpui::ElementId| {
            let left_emit = emit.clone();
            let right_emit = emit.clone();
            div()
                .id(id)
                .absolute()
                .when(occludes, |this| this.occlude())
                .when(!occludes, |this| {
                    this.block_mouse_except_scroll().on_scroll(|event, _, _| {
                        if event.gesture_phase == gpui::ScrollPhase::Began {
                            ardia_telemetry::counts::count("command_bar_swipes_through");
                        }
                    })
                })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    if closes_popover {
                        ardia_telemetry::counts::count("popover_press_closes");
                    }
                    close_on_press(&left_emit, window, cx);
                })
                .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    close_on_press(&right_emit, window, cx);
                })
        };
        let catcher = if toolbar_controls.is_empty() {
            surface("overlay-catcher".into())
                .inset_0()
                .into_any_element()
        } else {
            let regions = toolbar_controls.iter().fold(
                vec![Bounds::new(Default::default(), viewport)],
                |areas, opening| {
                    areas
                        .into_iter()
                        .flat_map(|area| subtract(area, opening))
                        .collect()
                },
            );
            div()
                .id("overlay-catcher")
                .absolute()
                .inset_0()
                .children(regions.into_iter().enumerate().map(|(index, bounds)| {
                    surface(index.into())
                        .left(bounds.origin.x)
                        .top(bounds.origin.y)
                        .w(bounds.size.width)
                        .h(bounds.size.height)
                }))
                .into_any_element()
        };
        deferred(catcher).with_priority(crate::window::overlay_layers::OVERLAY_CATCHER_PRIORITY)
    }
}
