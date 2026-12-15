use std::rc::Rc;
use std::sync::Arc;

use ardia_state::{ProfileId, TabId};
use ardia_theme::tokens::radius;
use gpui::{
    AnyElement, App, Hsla, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*,
};

use super::{OPENER_HOLD, Player, with_motion};
use crate::media::compact::{Hold, focusable, session_title};
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::{focus_ring, keyboard_focus, keyboard_only};
use crate::scale::px;
use crate::window::chrome::Chrome;

pub(super) fn switch_to(
    c: &Chrome,
    motion_key: &str,
    profile: &ProfileId,
    tab: &TabId,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let host = Arc::clone(c.host);
    let window_id = c.window.id.clone();
    let profile = profile.clone();
    let tab = tab.clone();
    let motion_key = motion_key.to_owned();
    move |window, _| {
        with_motion(&motion_key, |m| {
            m.note_switch(crate::sidebar::motion_clock::now())
        });
        host.choose_sidebar_player(&window_id, &profile, tab.clone());
        window.refresh();
    }
}

pub(super) fn keyboard_switch(
    c: &Chrome,
    id: gpui::ElementId,
    element: gpui::Stateful<gpui::Div>,
    enabled: bool,
    corner: f32,
    holds: Option<(String, usize)>,
) -> AnyElement {
    let hold = holds.map(|(motion_key, index)| -> Hold {
        Rc::new(move |focused| with_motion(&motion_key, |m| m.hold(index, focused)))
    });
    focusable(c, id, element, enabled, corner, hold)
}

#[derive(IntoElement)]
struct StackOpener {
    id: gpui::ElementId,
    target: gpui::Stateful<gpui::Div>,
    motion_key: String,
    ring: Hsla,
}

impl RenderOnce for StackOpener {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = keyboard_focus(&self.id, true, window, cx);
        let focused = focus.is_focused(window);
        if with_motion(&self.motion_key, |m| m.hold(OPENER_HOLD, focused)) {
            window.request_animation_frame();
        }
        div()
            .debug_selector(|| "sidebar-player-opener".into())
            .absolute()
            .inset_0()
            .child(keyboard_only(self.target, &focus))
            .when(focused, |this| {
                this.child(focus_ring(self.ring, radius::panel(), false))
            })
    }
}

pub(super) fn stack_opener(
    c: &Chrome,
    key: &str,
    motion_key: &str,
    profile: &ProfileId,
    count: usize,
    (tab_id, tab, session): &Player,
) -> AnyElement {
    let title = session_title(tab, session);
    let run = switch_to(c, motion_key, profile, tab_id);
    let id = gpui::ElementId::from(SharedString::from(format!("{key}:opener")));
    let target = div()
        .id(id.clone())
        .debug_selector(|| "sidebar-player-opener-focus".into())
        .a11y_button(format!("{count} more playing, switch to {title}"))
        .absolute()
        .left_0()
        .bottom_0()
        .w(px(0.0))
        .h(px(0.0))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            run(window, cx);
        });
    StackOpener {
        id,
        target,
        motion_key: motion_key.to_owned(),
        ring: c.p.form_accent,
    }
    .into_any_element()
}
