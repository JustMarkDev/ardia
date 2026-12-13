use crate::sidebar::strip_layout::{LIGHTS_GAP, TRAFFIC_LIGHTS_WIDTH};
use crate::window::caption_buttons::WindowFrame;

pub fn strip_left(frame: WindowFrame, menu: bool) -> f32 {
    if !frame.full_screen {
        TRAFFIC_LIGHTS_WIDTH + LIGHTS_GAP
    } else if menu {
        full_screen_menu_right(frame) + LIGHTS_GAP
    } else {
        8.0
    }
}

pub fn full_screen_menu_right(frame: WindowFrame) -> f32 {
    use crate::window::caption_buttons::{caption_metrics_of, control_center, platform};
    control_center(ardia_theme::layout::lights::TOP_STRIP_CENTER, 0, frame)[0]
        + caption_metrics_of(platform()).button / 2.0
}

pub fn strip_right(controls: f32) -> f32 {
    84.0f32.max(controls + 8.0 + 6.0)
}
