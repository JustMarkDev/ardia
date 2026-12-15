use ardia_state::tabs::Tab;
use gpui::{AnyElement, IntoElement, div, prelude::*};

use crate::look::Look;
use crate::primitives::favicon::{Favicon, render_favicon};
use crate::sidebar::row_look::{self, RowMarks};
use crate::window::chrome::Chrome;

pub(crate) fn member_icon(c: &Chrome, tab: &Tab, marks: RowMarks, side: f32) -> AnyElement {
    let favicon = c.tile_favicon(tab);
    let drawn = render_favicon(&favicon, side, c.p);
    faded_icon(c.look, marks, &favicon, side, drawn)
}

pub(crate) fn faded_icon(
    look: &Look,
    marks: RowMarks,
    favicon: &Favicon,
    side: f32,
    icon: impl IntoElement,
) -> AnyElement {
    let lift = row_look::favicon_lift(look, favicon);
    div()
        .flex_none()
        .relative()
        .when(marks.icon_dimmed(), |this| {
            this.opacity(marks.icon_opacity(&lift))
        })
        .children(row_look::favicon_chip(&lift, side))
        .child(icon)
        .into_any_element()
}
