use ardia_state::windows::Toast;
use ardia_theme::layout::panel;

use super::{has_two_buttons, toast_layout, toast_motion};
use crate::window::layout::{ChromeLayout, Rect};

pub(crate) struct Placement {
    pub top: f32,
    pub lean_left: f32,
    pub lean_right: f32,
}

pub(crate) fn stack(layout: &ChromeLayout, page: Rect, shown: &[&Toast]) -> Placement {
    let widest = shown
        .iter()
        .map(|toast| crate::primitives::toasts::toast_width(Some(page.w), has_two_buttons(toast)))
        .fold(0.0, f32::max);
    let (lean_left, lean_right) = crate::window::overlay_stage::centring_insets(
        layout,
        page.x,
        page.right(),
        widest + 2.0 * toast_layout::EDGE,
    );
    let edge = crate::window::caption_buttons::page_top_clear_of_corner(
        layout,
        page.x + lean_left + (page.w - lean_left - lean_right - widest) / 2.0,
        widest,
        page.y,
    );
    let gap = if edge > page.y {
        panel::POPOVER_MARGIN
            .max(toast_motion::ARRIVE_DROP)
            .max(toast_motion::LEAVE_RISE)
    } else {
        panel::POPOVER_MARGIN
    };
    Placement {
        top: edge + gap,
        lean_left,
        lean_right,
    }
}
