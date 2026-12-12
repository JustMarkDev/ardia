use std::time::Instant;

use ardia_theme::tokens::{IconButtonSize, icon_button, space};
use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, prelude::*};

use crate::msg::Msg;
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::IconButton;
use crate::primitives::icons::Icon;
use crate::scale::px;
use crate::window::chrome::Chrome;
use crate::window::motion::{Curve, Motion};
use crate::window::page_overlays::{CONTROL_PILL_MOTION, PaneOverlayMsg};

const SIZE: IconButtonSize = icon_button::M;
const SLOT: f32 = space::XS + SIZE.box_size;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct HideReveal(Option<Motion>);

impl HideReveal {
    pub(super) fn hover(&mut self, hovered: bool, reduce_motion: bool, now: Instant) {
        let shown = if hovered { 1.0 } else { 0.0 };
        let motion = self.0.get_or_insert(Motion::rest(0.0));
        if reduce_motion {
            motion.snap(shown);
        } else {
            motion.go(shown, CONTROL_PILL_MOTION, Curve::EaseOut, now);
        }
    }

    pub(super) fn running(&self, now: Instant) -> bool {
        self.0.is_some_and(|motion| motion.running(now))
    }

    pub(super) fn width(&self, now: Instant) -> f32 {
        SLOT * self.0.map_or(0.0, |motion| motion.value(now))
    }
}

pub(super) fn hide_button(c: &Chrome, live: bool, width: f32) -> AnyElement {
    let dismiss = Msg::PaneOverlay(PaneOverlayMsg::DismissControlPill);
    let button = if live && width <= 0.0 {
        let emit = c.emit.clone();
        div()
            .id("control-pill-hide")
            .a11y_button("Hide control pill")
            .size(px(SIZE.box_size))
            .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
                emit.send(dismiss.clone(), window, cx)
            })
            .into_any_element()
    } else {
        IconButton::new("control-pill-hide", Icon::XMark, c.p)
            .size(SIZE)
            .capsule()
            .color(c.p.text_secondary)
            .disabled(!live)
            .tooltip("Hide control pill", c.p)
            .on_click(c.emit.click(dismiss))
            .into_any_element()
    };
    div()
        .debug_selector(|| "control-pill-hide".into())
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(SIZE.box_size))
        .overflow_hidden()
        .opacity(width / SLOT)
        .child(div().absolute().top_0().right_0().child(button))
        .into_any_element()
}
