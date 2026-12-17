use std::collections::HashMap;

use ardia_state::WindowId;
use gpui::{AnyElement, Bounds, IntoElement, Pixels, Styled, canvas};

use crate::window::layout::Rect;

crate::window::forget::window_state! {
    static DRAWN: HashMap<(WindowId, &'static str), Bounds<Pixels>>;
}

pub fn probe(window: &WindowId, anchor: &'static str, followed: bool) -> AnyElement {
    let window = window.clone();
    canvas(
        move |bounds, drawing, _| {
            let moved = DRAWN
                .with_borrow_mut(|drawn| drawn.insert((window.clone(), anchor), bounds))
                != Some(bounds);
            if moved && followed {
                drawing.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

pub fn bounds(window: &WindowId, anchor: &'static str) -> Option<Bounds<Pixels>> {
    DRAWN.with_borrow(|drawn| drawn.get(&(window.clone(), anchor)).copied())
}

pub fn rect(window: &WindowId, anchor: &'static str) -> Option<Rect> {
    let drawn = bounds(window, anchor)?;
    let point = crate::scale::points;
    Some(Rect::new(
        point(drawn.left()),
        point(drawn.top()),
        point(drawn.size.width),
        point(drawn.size.height),
    ))
}
