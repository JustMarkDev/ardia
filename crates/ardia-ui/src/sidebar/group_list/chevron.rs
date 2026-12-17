use ardia_state::GroupId;
use gpui::{
    AnyElement, App, Hsla, InteractiveElement, IntoElement, ParentElement, RenderOnce, Styled,
    Window,
};

use super::motion::group_ui;
use super::{CHEVRON_BOX, glyphs};

#[derive(IntoElement)]
pub(super) struct Chevron {
    pub(super) group: GroupId,
    pub(super) open: bool,
    pub(super) color: Hsla,
}

#[cfg(test)]
thread_local! {
    pub(crate) static CHEVRON_DRAWN: std::cell::RefCell<std::collections::HashMap<GroupId, f32>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

pub(crate) fn disclosure(color: Hsla, open: f32) -> AnyElement {
    glyphs::turned(
        glyphs::CHEVRON_DOWN,
        CHEVRON_BOX,
        color,
        -std::f32::consts::FRAC_PI_2 * (1.0 - open),
    )
    .into_any_element()
}

impl RenderOnce for Chevron {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (open, moving) = group_ui(window, cx).open(&self.group, self.open);
        if moving {
            window.request_animation_frame();
        }
        #[cfg(test)]
        CHEVRON_DRAWN.with(|drawn| drawn.borrow_mut().insert(self.group.clone(), open));
        let group = self.group;
        gpui::div()
            .flex_none()
            .debug_selector(move || format!("group-chevron:{group}"))
            .child(disclosure(self.color, open))
    }
}
