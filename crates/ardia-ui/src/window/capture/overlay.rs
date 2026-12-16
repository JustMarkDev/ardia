use std::sync::Arc;

use ardia_theme::tokens::space;
use gpui::{
    AnyElement, App, Context, CursorStyle, DispatchPhase, FontWeight, ImageSource, KeyDownEvent,
    MouseButton, MouseExitEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, RenderImage, ScrollEvent,
    SharedString, Window, canvas, div, img, prelude::*,
};

use crate::keybindings::Dismiss;
use crate::primitives::tokens::type_size;
use crate::scale::px;
use crate::window::browser_window::BrowserWindowView;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;
use crate::window::page_overlays::{
    HAIRLINE, HudShape, NOTICE_HEIGHT, STATUS_HEIGHT, hud_plate, window_colors,
};
use crate::window::place_at::PlaceAt;

use super::model::{CaptureMsg, CaptureRect};
use super::pane_points;

pub const CAPTURE_HINT: &str = "Drag to capture \u{b7} Esc to cancel";
pub const CAPTURE_BLOCK_HINT_MAC: &str = "Click or drag to capture \u{b7} \u{2318}-scroll for a bigger or smaller block \u{b7} Esc to cancel";
pub const CAPTURE_BLOCK_HINT_CTRL: &str = "Click or drag to capture \u{b7} Ctrl-scroll for a bigger or smaller block \u{b7} Esc to cancel";

pub fn capture_block_hint_on(platform: ardia_state::shortcuts::Platform) -> &'static str {
    if platform.is_mac() {
        CAPTURE_BLOCK_HINT_MAC
    } else {
        CAPTURE_BLOCK_HINT_CTRL
    }
}
pub(super) const RING: f32 = 4.0;
pub(super) const LENS_PADDING: f32 = ardia_theme::tokens::space::S;
const HINT_TOP: f32 = 12.0;
const BADGE_GAP: f32 = ardia_theme::tokens::space::S;
const BADGE_EDGE_ROOM: f32 = 60.0;
const CORNER: f32 = ardia_theme::tokens::radius::CONTROL;
const WASH: f32 = 0.25;

pub struct LensScene {
    pub outer: CaptureRect,
    pub opacity: f32,
    pub label: Option<String>,
}

pub struct CaptureScene {
    pub pane: Rect,
    pub picture: Arc<RenderImage>,
    pub lens: Option<LensScene>,
    pub blocks_hint: bool,
}

fn page_px(points: f32) -> gpui::Pixels {
    gpui::px(points)
}

fn pane_corners<E: Styled>(element: E, c: &Chrome) -> E {
    let corner = px(c.layout.frame.radius);
    let element = element.rounded_bl(corner).rounded_br(corner);
    if c.layout.toolbar > 0.0 {
        element
    } else {
        element.rounded_tl(corner).rounded_tr(corner)
    }
}

impl BrowserWindowView {
    pub(crate) fn capture_layer(
        &self,
        c: &Chrome,
        scene: CaptureScene,
        cx: &Context<Self>,
    ) -> AnyElement {
        let pane = scene.pane;
        let size = pane_points(pane);
        div()
            .id("capture-overlay")
            .debug_selector(|| "capture-overlay".into())
            .place_at(pane)
            .overflow_hidden()
            .occlude()
            .cursor(CursorStyle::Crosshair)
            .track_focus(self.capture.focus())
            .key_context("Capture")
            .on_action(cx.listener(|view, _: &Dismiss, window, cx| {
                view.capture(CaptureMsg::Cancel, window, cx)
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event, window, cx| {
                    view.capture_pressed(pane, event, window, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|view, _, window, cx| {
                    cx.stop_propagation();
                    view.capture(CaptureMsg::Cancel, window, cx)
                }),
            )
            .on_scroll(
                cx.listener(|view, event: &ScrollEvent, _, cx| view.capture_scrolled(event, cx)),
            )
            .on_key_down(
                cx.listener(|view, event: &KeyDownEvent, _, cx| view.capture_key(event, cx)),
            )
            .child(pane_corners(
                img(ImageSource::Render(Arc::clone(&scene.picture)))
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Fill)
                    .grayscale(true),
                c,
            ))
            .child(pane_corners(
                div()
                    .absolute()
                    .inset_0()
                    .bg(crate::primitives::theme_bridge::hsla(
                        ardia_theme::tokens::media::BACKDROP,
                    )
                    .opacity(WASH)),
                c,
            ))
            .children(scene.lens.map(|shown| lens(c, &scene.picture, shown, size)))
            .child(hint(c, scene.blocks_hint))
            .child(input_tracker(pane, cx))
            .into_any_element()
    }
}

fn lens(c: &Chrome, picture: &Arc<RenderImage>, shown: LensScene, pane: (f32, f32)) -> AnyElement {
    let scale = crate::scale::current();
    let outer = shown.outer;
    let inner = outer.grown(-RING * scale);
    let fits =
        |corner: f32, rect: CaptureRect| page_px((corner * scale).min(rect.w.min(rect.h) / 2.0));
    div()
        .absolute()
        .inset_0()
        .opacity(shown.opacity)
        .when(inner.w > 0.0 && inner.h > 0.0, |this| {
            this.child(
                div()
                    .absolute()
                    .left(page_px(inner.x))
                    .top(page_px(inner.y))
                    .w(page_px(inner.w))
                    .h(page_px(inner.h))
                    .rounded(fits(CORNER, inner))
                    .overflow_hidden()
                    .debug_selector(|| "capture-selection".into())
                    .child(
                        img(ImageSource::Render(Arc::clone(picture)))
                            .absolute()
                            .left(page_px(-inner.x))
                            .top(page_px(-inner.y))
                            .w(page_px(pane.0))
                            .h(page_px(pane.1))
                            .object_fit(ObjectFit::Fill),
                    ),
            )
        })
        .child(
            div()
                .absolute()
                .left(page_px(outer.x))
                .top(page_px(outer.y))
                .w(page_px(outer.w))
                .h(page_px(outer.h))
                .debug_selector(|| "capture-lens".into())
                .border(px(RING))
                .border_color(c.p.panel)
                .rounded(fits(CORNER + RING, outer)),
        )
        .children(shown.label.map(|label| size_badge(c, inner, pane, label)))
        .into_any_element()
}

fn size_badge(c: &Chrome, rect: CaptureRect, pane: (f32, f32), label: String) -> AnyElement {
    let scale = crate::scale::current();
    let gap = BADGE_GAP * scale;
    let height = (STATUS_HEIGHT + 2.0 * HAIRLINE) * scale;
    let below = rect.y + rect.h + RING * scale + gap;
    let top = if below + height <= pane.1 {
        below
    } else {
        rect.y + gap
    };
    let center = rect.x + rect.w / 2.0;
    let room = BADGE_EDGE_ROOM * scale;
    let colors = window_colors(c.look.dark);
    div()
        .absolute()
        .left(page_px(rect.x))
        .top(page_px(top))
        .w(page_px(rect.w))
        .flex()
        .map(|this| {
            if center < room {
                this.justify_start()
            } else if center > pane.0 - room {
                this.justify_end()
            } else {
                this.justify_center()
            }
        })
        .child(
            hud_plate(HudShape::Capsule, STATUS_HEIGHT, c.look.dark).child(
                div()
                    .debug_selector(|| "capture-size".into())
                    .h(px(STATUS_HEIGHT))
                    .px(px(space::M))
                    .flex()
                    .items_center()
                    .text_size(px(type_size::small()))
                    .text_color(colors.status_text)
                    .whitespace_nowrap()
                    .child(SharedString::from(label)),
            ),
        )
        .into_any_element()
}

fn hint(c: &Chrome, blocks: bool) -> AnyElement {
    div()
        .absolute()
        .top(px(HINT_TOP))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .debug_selector(move || {
            if blocks {
                "capture-hint:blocks".into()
            } else {
                "capture-hint:drag".into()
            }
        })
        .child(
            hud_plate(HudShape::Capsule, NOTICE_HEIGHT, c.look.dark).child(
                div()
                    .debug_selector(|| "capture-hint".into())
                    .h(px(NOTICE_HEIGHT))
                    .px(px(space::L))
                    .flex()
                    .items_center()
                    .text_size(px(type_size::small()))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.p.text)
                    .whitespace_nowrap()
                    .child(if blocks {
                        capture_block_hint_on(ardia_state::shortcuts::Platform::current())
                    } else {
                        CAPTURE_HINT
                    }),
            ),
        )
        .into_any_element()
}

fn input_tracker(pane: Rect, cx: &Context<BrowserWindowView>) -> AnyElement {
    let exited = cx.listener(|view, _: &MouseExitEvent, _, cx| view.capture_left(cx));
    let moved = cx.listener(move |view, event: &MouseMoveEvent, _, cx| {
        view.capture_moved(pane, event, cx);
        view.capture_hovered(pane, event, cx);
    });
    let released = cx
        .listener(move |view, event: &MouseUpEvent, _, cx| view.capture_released(pane, event, cx));
    canvas(
        |_, _, _| {},
        move |_, _, window: &mut Window, _: &mut App| {
            window.on_mouse_event(move |event: &MouseExitEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    exited(event, window, cx)
                }
            });
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    moved(event, window, cx)
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    released(event, window, cx)
                }
            });
        },
    )
    .absolute()
    .size_full()
    .into_any_element()
}
