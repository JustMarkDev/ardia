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
use crate::window::layout::Rect;
use ardia_theme::tokens::radius;

pub const POPUP_SLOT: &str = "extension-popup";
pub const POPUP_MIN: (f32, f32) = (25.0, 25.0);
pub const POPUP_MAX: (f32, f32) = (800.0, 600.0);
pub const POPUP_EDGE: f32 = 8.0;
pub const POPUP_GAP: f32 = ardia_theme::tokens::space::S;
pub const WEB_STORE_URL: &str = "https://chromewebstore.google.com/category/extensions";

crate::window::forget::window_state! {
    static ANCHORS: HashMap<(WindowId, String), Bounds<Pixels>>;
}

pub(crate) fn point_anchor(point: gpui::Point<Pixels>) -> Rect {
    Rect::new(
        crate::scale::points(point.x),
        crate::scale::points(point.y),
        0.0,
        0.0,
    )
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

fn usable_scale(scale: f32) -> Option<f32> {
    (scale.is_finite() && scale > 0.0).then_some(scale)
}

pub fn content_points(
    dips: f32,
    content_scale: Option<f32>,
    window_scale: f32,
    interface_scale: f32,
) -> f32 {
    let window = usable_scale(window_scale).unwrap_or(1.0);
    let content = content_scale.and_then(usable_scale).unwrap_or(window);
    let interface = usable_scale(interface_scale).unwrap_or(1.0);
    let device = (dips * content - 1e-3).ceil();
    device / window / interface
}

pub fn popup_size(popup: &ExtensionPopupView, window_scale: f32) -> (f32, f32) {
    let (width, height) = if popup.sized { popup.size } else { POPUP_MIN };
    let clamp = |value: f32, min: f32, max: f32| {
        if value.is_finite() {
            value.ceil().clamp(min, max)
        } else {
            min
        }
    };
    let points = |dips: f32| {
        content_points(
            dips,
            popup.content_scale,
            window_scale,
            crate::scale::current(),
        )
    };
    (
        points(clamp(width, POPUP_MIN.0, POPUP_MAX.0)) + 1.0,
        points(clamp(height, POPUP_MIN.1, POPUP_MAX.1)) + 1.0,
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

pub fn fitted_top(top: f32, height: f32, window_height: f32) -> f32 {
    let top = top.max(POPUP_EDGE);
    if window_height <= 0.0 || top + POPUP_MIN.1 + POPUP_EDGE <= window_height {
        return top;
    }
    let fitted = height.min((window_height - 2.0 * POPUP_EDGE).max(POPUP_MIN.1));
    (window_height - fitted - POPUP_EDGE).max(POPUP_EDGE)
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
    let slot = ardia_state::TabId::new(POPUP_SLOT);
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
    window_scale: f32,
    body: Option<AnyElement>,
) -> AnyElement {
    let (width, height) = popup_size(popup, window_scale);
    let width = fitted_width(width, window_width);
    let active = c.active;
    let in_split = active.is_some_and(|tab| c.state.split_of(tab.id.as_str()).is_some());
    let live = (!in_split || c.layout.sidebar_shows_address())
        .then(|| anchor_of(&c.window.id, &popup.extension_id))
        .flatten()
        .map(|bounds| {
            (
                crate::scale::points(bounds.origin.x),
                crate::scale::points(bounds.origin.y),
                crate::scale::points(bounds.size.width),
                crate::scale::points(bounds.size.height),
            )
        });
    let anchor = live
        .or_else(|| {
            popup
                .anchor
                .map(|anchor| (anchor.x, anchor.y, anchor.w, anchor.h))
        })
        .unwrap_or_else(|| fallback_anchor(c.layout, width, window_width));
    let (left, top) = popup_origin(anchor, width, window_width);
    let top = fitted_top(top, height, c.layout.height);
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
            anchor: None,
            name: "X".into(),
            view: None,
            size,
            content_scale: None,
            sized,
        }
    }

    #[test]
    fn popups_size_like_the_old_action_popup() {
        assert_eq!(
            popup_size(&popup((320.0, 480.0), true), 1.0),
            (321.0, 481.0)
        );
        assert_eq!(popup_size(&popup((5000.0, 1.0), true), 1.0), (801.0, 26.0));
        assert_eq!(
            popup_size(&popup((f32::NAN, f32::INFINITY), true), 1.0),
            (26.0, 26.0)
        );
        assert_eq!(popup_size(&popup((320.0, 480.0), false), 1.0), (26.0, 26.0));
    }

    fn scaled(size: (f32, f32), content_scale: Option<f32>) -> ExtensionPopupView {
        ExtensionPopupView {
            content_scale,
            ..popup(size, true)
        }
    }

    #[test]
    fn a_popup_drawn_larger_than_the_window_scale_gets_a_card_that_holds_all_of_it() {
        assert_eq!(
            popup_size(&scaled((320.0, 480.0), Some(1.1)), 1.0),
            (353.0, 529.0)
        );
        assert_eq!(
            popup_size(&scaled((800.0, 600.0), Some(1.1)), 1.0),
            (881.0, 661.0)
        );
        assert_eq!(
            popup_size(&scaled((320.0, 480.0), Some(1.875)), 1.5),
            (401.0, 601.0)
        );
    }

    #[test]
    fn a_popup_without_an_engine_scale_follows_the_window_scale() {
        for window_scale in [1.0, 1.25, 1.5, 2.0] {
            let (width, height) = popup_size(&scaled((320.0, 480.0), None), window_scale);
            assert_eq!((width, height), (321.0, 481.0), "{window_scale}");
            let (width, height) =
                popup_size(&scaled((320.0, 480.0), Some(window_scale)), window_scale);
            assert_eq!((width, height), (321.0, 481.0), "{window_scale}");
        }
        for unusable in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(
                popup_size(&scaled((320.0, 480.0), Some(unusable)), 1.0),
                (321.0, 481.0)
            );
        }
    }

    #[test]
    fn every_scale_mix_gives_the_page_at_least_its_device_pixels() {
        let content_scales = [
            None,
            Some(1.0),
            Some(1.1),
            Some(1.25),
            Some(1.5),
            Some(1.65),
            Some(2.25),
            Some(3.0),
        ];
        let window_scales = [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];
        for interface in [0.8, 0.9, 1.0, 1.1, 1.25, 1.5] {
            for content_scale in content_scales {
                for window_scale in window_scales {
                    for dips in (25..=800).step_by(7) {
                        let dips = dips as f32;
                        let points = content_points(dips, content_scale, window_scale, interface);
                        let card = (points * interface * window_scale).round();
                        let page = dips * content_scale.unwrap_or(window_scale);
                        assert!(
                            card + 0.01 >= page.floor(),
                            "{dips} dips at {content_scale:?} on {window_scale} with interface {interface}: card {card} < page {page}"
                        );
                        assert!(
                            card <= page.ceil() + 1.0,
                            "{dips} dips at {content_scale:?} on {window_scale} with interface {interface}: card {card} >> page {page}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_interface_scale_never_shrinks_a_popup_below_its_page() {
        crate::scale::for_each_test_scale(|interface| {
            let (width, height) = popup_size(&scaled((320.0, 480.0), None), 1.0);
            assert!(
                ((width - 1.0) * interface - 320.0).abs() < 0.01,
                "{interface}"
            );
            assert!(
                ((height - 1.0) * interface - 480.0).abs() < 0.01,
                "{interface}"
            );
        });
    }

    #[test]
    fn popups_wider_than_the_window_shrink_to_fit_between_its_edges() {
        let window_width = 600.0;
        let (width, _) = popup_size(&popup((800.0, 480.0), true), 1.0);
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

    #[test]
    fn native_anchors_below_a_short_window_stay_inside_the_viewport() {
        let (_, raw_top) = popup_origin((200.0, 410.0, 28.0, 32.0), 280.0, 800.0);
        let top = fitted_top(raw_top, 220.0, 400.0);
        let height = fitted_height(220.0, top, 400.0);
        assert!(top >= POPUP_EDGE);
        assert!(top + height <= 400.0 - POPUP_EDGE + 0.01);
        assert_eq!(fitted_top(48.0, 400.0, 400.0), 48.0);
    }
}
