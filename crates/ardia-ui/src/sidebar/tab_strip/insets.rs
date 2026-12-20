use crate::primitives::theme_bridge::mac_traffic_lights_end;
use crate::sidebar::strip_layout::{CONTROLS_INSET, LIGHTS_GAP, TRAFFIC_LIGHTS_WIDTH};
use crate::window::caption_buttons::{Control, WindowFrame};
use ardia_state::shortcuts::Platform;

pub(super) fn strip_lights_width() -> f32 {
    if crate::window::caption_buttons::platform() == Platform::Mac {
        let first = ardia_theme::layout::lights::TOP_STRIP_CENTER[0];
        TRAFFIC_LIGHTS_WIDTH.max(mac_traffic_lights_end(first, 0.0))
    } else {
        TRAFFIC_LIGHTS_WIDTH
    }
}

pub fn strip_keeps_light_slot(platform: Platform, frame: WindowFrame, peeking: bool) -> bool {
    platform == Platform::Mac
        || (!peeking && !crate::window::caption_buttons::strip_slot_empty(platform, frame))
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

pub fn peek_controls_right(frame: WindowFrame, shown: &[Control]) -> f32 {
    use crate::window::caption_buttons::{
        caption_metrics_of, control_center, platform, spot_metrics,
    };
    shown.last().map_or(0.0, |last| {
        let width = if *last == Control::Menu {
            caption_metrics_of(platform()).button
        } else {
            spot_metrics(frame).button
        };
        control_center(
            ardia_theme::layout::lights::TOP_STRIP_CENTER,
            shown.len() - 1,
            frame,
        )[0] + width / 2.0
            + LIGHTS_GAP
    })
}
