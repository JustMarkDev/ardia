use crate::primitives::theme_bridge::mac_traffic_lights_end;
use crate::sidebar::strip_layout::{CONTROLS_INSET, LIGHTS_GAP, TRAFFIC_LIGHTS_WIDTH};
use crate::window::caption_buttons::WindowFrame;

pub(super) fn strip_lights_width() -> f32 {
    if crate::window::caption_buttons::platform() == ardia_state::shortcuts::Platform::Mac {
        let first = ardia_theme::layout::lights::TOP_STRIP_CENTER[0];
        TRAFFIC_LIGHTS_WIDTH.max(mac_traffic_lights_end(first, 0.0))
    } else {
        TRAFFIC_LIGHTS_WIDTH
    }
}

pub fn strip_left(frame: WindowFrame, menu: bool) -> f32 {
    if !frame.full_screen {
        strip_lights_width() + LIGHTS_GAP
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
    84.0f32.max(controls + CONTROLS_INSET + ardia_theme::tokens::space::S)
}

pub fn peek_controls_right(frame: WindowFrame, count: usize) -> f32 {
    use crate::window::caption_buttons::{control_center, spot_metrics};
    count.checked_sub(1).map_or(0.0, |last| {
        control_center(ardia_theme::layout::lights::TOP_STRIP_CENTER, last, frame)[0]
            + spot_metrics(frame).button / 2.0
            + LIGHTS_GAP
    })
}
