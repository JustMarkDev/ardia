use std::collections::HashMap;

use ardia_state::WindowId;
use ardia_theme::layout::panel;
use gpui::{
    AnyElement, Bounds, Corners, IntoElement, ParentElement, Pixels, Styled, canvas, div,
    prelude::*,
};

use crate::host_data::ExtensionPopupView;
use crate::primitives::controls::{CardTone, card_surface};
use crate::scale::px;
use crate::window::chrome::Chrome;
use ardia_theme::tokens::radius;

pub const POPUP_MIN: (f32, f32) = (25.0, 25.0);
pub const POPUP_MAX: (f32, f32) = (800.0, 600.0);
pub const POPUP_EDGE: f32 = 8.0;
pub const POPUP_GAP: f32 = ardia_theme::tokens::space::S;
pub const WEB_STORE_URL: &str = "https://chromewebstore.google.com/category/extensions";

crate::window::forget::window_state! {
    static ANCHORS: HashMap<(WindowId, String), Bounds<Pixels>>;
}

pub fn record_anchor(window: &WindowId, slot: &str, bounds: Bounds<Pixels>) -> bool {
    ANCHORS.with(|anchors| {
        anchors
            .borrow_mut()
            .insert((window.clone(), slot.to_owned()), bounds)
            != Some(bounds)
    })
}

pub fn anchor_of(window: &WindowId, slot: &str) -> Option<Bounds<Pixels>> {
    ANCHORS.with(|anchors| {
        let anchors = anchors.borrow();
        anchors
            .get(&(window.clone(), slot.to_owned()))
            .or_else(|| anchors.get(&(window.clone(), "*".to_owned())))
            .copied()
    })
}

pub fn anchor_probe(window: &WindowId, slot: &str) -> AnyElement {
    let window = window.clone();
    let slot = slot.to_owned();
    canvas(
        move |bounds, frame, _| {
            if record_anchor(&window, &slot, bounds) {
                frame.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

pub fn popup_size(popup: &ExtensionPopupView) -> (f32, f32) {
    let (width, height) = if popup.sized { popup.size } else { POPUP_MIN };
    let clamp = |value: f32, min: f32, max: f32| {
        if value.is_finite() {
            value.ceil().clamp(min, max)
        } else {
            min
        }
    };
    (
        clamp(width, POPUP_MIN.0, POPUP_MAX.0) + 1.0,
        clamp(height, POPUP_MIN.1, POPUP_MAX.1) + 1.0,
    )
}

pub fn popup_corners() -> Corners<Pixels> {
    Corners::all(px(radius::card()))
}

pub fn popup_origin(anchor: (f32, f32, f32, f32), width: f32, window_width: f32) -> (f32, f32) {
    let (x, y, w, h) = anchor;
    let right = x + w - width;
    let left = if window_width > 0.0 {
        right.min(window_width - width - POPUP_EDGE).max(POPUP_EDGE)
    } else {
        right.max(POPUP_EDGE)
    };
    (left, y + h + POPUP_GAP)
}

pub fn fallback_anchor(
    layout: &crate::window::layout::ChromeLayout,
    width: f32,
    window_width: f32,
) -> (f32, f32, f32, f32) {
    let page = layout.page();
    let right = page.right() - panel::POPOVER_MARGIN;
    let (left, _) = popup_origin((right, page.y - POPUP_GAP, 0.0, 0.0), width, window_width);
    let edge =
        crate::window::caption_buttons::page_top_clear_of_corner(layout, left, width, page.y);
    (right, edge + panel::POPOVER_MARGIN - POPUP_GAP, 0.0, 0.0)
}

pub fn fitted_width(width: f32, window_width: f32) -> f32 {
    if window_width > 0.0 {
        width.min(window_width - 2.0 * POPUP_EDGE).max(POPUP_MIN.0)
    } else {
        width
    }
}

pub fn fitted_height(height: f32, top: f32, window_height: f32) -> f32 {
    height
        .min(window_height - top - POPUP_EDGE)
        .max(POPUP_MIN.1)
}

pub(crate) fn popup_body(
    natives: &mut crate::window::native_views::NativeViews,
    popup: Option<&ExtensionPopupView>,
    background: gpui::Hsla,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) -> Option<AnyElement> {
    let slot = ardia_state::TabId::new("extension-popup");
    let handle = popup.and_then(|popup| popup.view);

    natives
        .attach(&slot, false, handle, background, window, cx)
        .map(|view| {
            view.set_round_visible_clip(true);
            natives.round(&slot, false, popup_corners(), window, cx);
            div().size_full().child(view).into_any_element()
        })
}

pub fn extension_popup(
    c: &Chrome,
    popup: &ExtensionPopupView,
    window_width: f32,
    body: Option<AnyElement>,
) -> AnyElement {
    let (width, height) = popup_size(popup);
    let width = fitted_width(width, window_width);
    let anchor = anchor_of(&c.window.id, &popup.extension_id)
        .map(|bounds| {
            (
                crate::scale::points(bounds.origin.x),
                crate::scale::points(bounds.origin.y),
                crate::scale::points(bounds.size.width),
                crate::scale::points(bounds.size.height),
            )
        })
        .unwrap_or_else(|| fallback_anchor(c.layout, width, window_width));
    let (left, top) = popup_origin(anchor, width, window_width);
    let height = fitted_height(height, top, c.layout.height);
    let sized = popup.sized;
    let card = card_surface(div(), CardTone::Page, c.p)
        .id("extension-popup")
        .debug_selector(|| "extension-popup".into())
        .w(px(width))
        .h(px(height))
        .occlude()
        .opacity(if popup.sized { 1.0 } else { 0.0 })
        .rounded(px(radius::card()))
        .child(
            div()
                .size_full()
                .rounded(px(radius::card()))
                .overflow_hidden()
                .children(body),
        );
    let card = if sized {
        crate::primitives::appear::rise(
            "extension-popup-in",
            crate::content::web_slot::page_hole_shell(card, radius::card()),
            crate::primitives::appear::Rise::lift(false),
        )
    } else {
        card.into_any_element()
    };
    div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .child(card)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn popup(size: (f32, f32), sized: bool) -> ExtensionPopupView {
        ExtensionPopupView {
            extension_id: "x".into(),
            name: "X".into(),
            view: None,
            size,
            sized,
        }
    }

    #[test]
    fn popups_size_like_the_old_action_popup() {
        assert_eq!(popup_size(&popup((320.0, 480.0), true)), (321.0, 481.0));
        assert_eq!(popup_size(&popup((5000.0, 1.0), true)), (801.0, 26.0));
        assert_eq!(
            popup_size(&popup((f32::NAN, f32::INFINITY), true)),
            (26.0, 26.0)
        );
        assert_eq!(popup_size(&popup((320.0, 480.0), false)), (26.0, 26.0));
    }

    #[test]
    fn popups_wider_than_the_window_shrink_to_fit_between_its_edges() {
        let window_width = 600.0;
        let (width, _) = popup_size(&popup((800.0, 480.0), true));
        let width = fitted_width(width, window_width);
        let (left, _) = popup_origin((560.0, 10.0, 28.0, 28.0), width, window_width);
        assert_eq!(width, 584.0);
        assert_eq!(left, POPUP_EDGE);
        assert_eq!(left + width, window_width - POPUP_EDGE);
    }

    #[test]
    fn popups_that_fit_keep_their_width() {
        assert_eq!(fitted_width(321.0, 1200.0), 321.0);
        assert_eq!(fitted_width(584.0, 600.0), 584.0);
        assert_eq!(fitted_width(321.0, 0.0), 321.0);
        assert_eq!(fitted_width(321.0, 20.0), POPUP_MIN.0);
    }

    #[test]
    fn popups_hang_under_their_button_and_stay_on_screen() {
        assert_eq!(
            popup_origin((900.0, 10.0, 28.0, 28.0), 300.0, 1200.0),
            (628.0, 44.0)
        );
        assert_eq!(
            popup_origin((100.0, 10.0, 28.0, 28.0), 300.0, 1200.0),
            (8.0, 44.0)
        );
        assert_eq!(
            popup_origin((1180.0, 10.0, 28.0, 28.0), 300.0, 1200.0),
            (892.0, 44.0)
        );
    }
}
