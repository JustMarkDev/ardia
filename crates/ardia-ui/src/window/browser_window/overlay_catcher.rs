use std::cell::Cell;

use gpui::{App, IntoElement, MouseButton, Styled, Window, deferred, div, prelude::*};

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
}

impl OverlayCatcher {
    pub(super) fn render(self) -> impl IntoElement {
        let Self {
            emit,
            occludes,
            closes_popover,
        } = self;
        let right_emit = emit.clone();
        deferred(
            div()
                .id("overlay-catcher")
                .absolute()
                .inset_0()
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
                    close_on_press(&emit, window, cx);
                })
                .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    close_on_press(&right_emit, window, cx);
                }),
        )
        .with_priority(crate::window::overlay_layers::OVERLAY_CATCHER_PRIORITY)
    }
}
