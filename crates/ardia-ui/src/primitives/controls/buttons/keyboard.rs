use super::*;

pub const FOCUS_RING_WIDTH: f32 = crate::primitives::tokens::border::FOCUS;
pub const FOCUS_RING_ALPHA: f32 = 0.5;

pub(crate) fn keyboard_focus(
    id: &ElementId,
    enabled: bool,
    window: &mut Window,
    cx: &mut App,
) -> gpui::FocusHandle {
    let key = ElementId::NamedChild(Arc::new(id.clone()), "keyboard-focus".into());
    window
        .use_keyed_state(key, cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone()
        .tab_stop(enabled)
}

pub fn presses_focused_button(keystroke: &gpui::Keystroke) -> bool {
    matches!(keystroke.key.as_str(), "space" | "enter") && !keystroke.modifiers.modified()
}

pub(crate) fn keyboard_only(element: Stateful<Div>, focus: &gpui::FocusHandle) -> Stateful<Div> {
    element
        .track_focus(focus)
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        .on_key_down(|event: &gpui::KeyDownEvent, _, cx| {
            if presses_focused_button(&event.keystroke) {
                cx.stop_propagation();
            }
        })
}

pub(crate) fn focus_ring(accent: Hsla, corner: f32, link: bool) -> Div {
    let outset = if link { 0.0 } else { FOCUS_RING_WIDTH };
    div()
        .debug_selector(|| "focus-ring".into())
        .absolute()
        .top(px(-outset))
        .left(px(-outset))
        .right(px(-outset))
        .bottom(px(-outset))
        .rounded(px(corner + outset))
        .border(px(FOCUS_RING_WIDTH))
        .border_color(accent.opacity(FOCUS_RING_ALPHA))
}
