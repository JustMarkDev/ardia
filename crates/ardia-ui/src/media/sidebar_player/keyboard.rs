use std::sync::Arc;

use ardia_state::{ProfileId, TabId};
use ardia_theme::tokens::radius;
use gpui::{
    AnyElement, App, Hsla, InteractiveElement, IntoElement, ParentElement, SharedString, Styled,
    Window, div, prelude::*,
};

use super::{OPENER_HOLD, Player, session_title, with_motion};
use crate::primitives::controls::{
    ArtworkButton, IconButton, focus_ring, keyboard_focus, keyboard_only,
};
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

#[derive(IntoElement)]
struct KeyboardSwitch {
    id: gpui::ElementId,
    target: SwitchTarget,
    enabled: bool,
    holds: Option<(String, usize)>,
}

enum SwitchTarget {
    Artwork(Box<ArtworkButton>),
    Plain {
        element: gpui::Stateful<gpui::Div>,
        corner: f32,
        ring: Hsla,
    },
}

impl RenderOnce for KeyboardSwitch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = keyboard_focus(&self.id, self.enabled, window, cx);
        let focused = self.enabled && focus.is_focused(window);
        if let Some((motion_key, index)) = &self.holds
            && with_motion(motion_key, |m| m.hold_row(*index, focused))
        {
            window.request_animation_frame();
        }
        match self.target {
            SwitchTarget::Artwork(button) => button.keyboard(focus).into_any_element(),
            SwitchTarget::Plain {
                element,
                corner,
                ring,
            } => keyboard_only(element, &focus)
                .when(focused, |this| this.child(focus_ring(ring, corner, false)))
                .into_any_element(),
        }
    }
}

pub(super) fn keyboard_switch(
    id: gpui::ElementId,
    button: ArtworkButton,
    enabled: bool,
    holds: Option<(String, usize)>,
) -> AnyElement {
    KeyboardSwitch {
        id,
        target: SwitchTarget::Artwork(Box::new(button)),
        enabled,
        holds,
    }
    .into_any_element()
}

pub(super) fn keyboard_target(
    c: &Chrome,
    id: gpui::ElementId,
    element: gpui::Stateful<gpui::Div>,
    enabled: bool,
    corner: f32,
    holds: Option<(String, usize)>,
) -> AnyElement {
    KeyboardSwitch {
        id,
        target: SwitchTarget::Plain {
            element,
            corner,
            ring: c.p.form_accent,
        },
        enabled,
        holds,
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct KeyboardButton {
    id: gpui::ElementId,
    button: IconButton,
    palette: crate::look::Palette,
    enabled: bool,
    holds: Option<(String, usize)>,
}

impl RenderOnce for KeyboardButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = keyboard_focus(&self.id, self.enabled, window, cx);
        let focused = self.enabled && focus.is_focused(window);
        if let Some((motion_key, index)) = &self.holds
            && with_motion(motion_key, |m| m.hold_row(*index, focused))
        {
            window.request_animation_frame();
        }
        self.button.keyboard(focus, &self.palette)
    }
}

pub(super) fn keyboard_button(
    c: &Chrome,
    id: gpui::ElementId,
    button: IconButton,
    enabled: bool,
    holds: Option<(String, usize)>,
) -> AnyElement {
    KeyboardButton {
        id,
        button,
        palette: *c.p,
        enabled,
        holds,
    }
    .into_any_element()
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
        if with_motion(&self.motion_key, |m| m.hold_row(OPENER_HOLD, focused)) {
            window.request_animation_frame();
        }
        div()
            .debug_selector(|| "sidebar-player-opener".into())
            .absolute()
            .inset_0()
            .child(keyboard_only(self.target, &focus))
            .when(focused, |this| {
                this.child(focus_ring(self.ring, radius::card(), false))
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
    let target = crate::primitives::controls::PushButton::surface(
        id.clone(),
        format!("{count} more playing, switch to {title}"),
        move |_, window, cx| run(window, cx),
    )
    .debug_selector(|| "sidebar-player-opener-focus".into())
    .absolute()
    .left_0()
    .bottom_0()
    .w(px(0.0))
    .h(px(0.0));
    StackOpener {
        id,
        target,
        motion_key: motion_key.to_owned(),
        ring: c.p.form_accent,
    }
    .into_any_element()
}
