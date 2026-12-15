use std::time::Duration;

use crate::scale::px;
use ardia_theme::SelectedTabGlow;
use gpui::{
    Animation, AnimationExt, AnyElement, ElementId, FontWeight, IntoElement, MouseButton,
    ParentElement, SharedString, Styled, div, prelude::*,
};

use crate::content::load_fill::{FLOOR as LOAD_FILL_FLOOR, FieldLoadFill, filled_at};
use crate::host::{PendingUpdate, UpdateStage};
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::tooltip;
use crate::primitives::glass::{GlassLook, GlassState};
use crate::primitives::glass_states::{
    GLASS_CONTROL_GROUP, GlassBacking, GlassStates, stateful_glass,
};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::outer_glow::outer_glow;
use crate::settings::updates::{format_update_bytes, format_update_transfer};
use crate::sidebar::row_look;
use crate::window::chrome::Chrome;

pub const HEIGHT: f32 = 28.0;
pub const PAD_X: f32 = 11.0;
pub const LABEL: &str = "Update";
pub const LABEL_SIZE: f32 = 12.0;
pub const GAP: f32 = 4.0;
pub const APPEAR: Duration = Duration::from_millis(240);

pub const GLYPH: f32 = 13.0;
const DOWNLOAD_FILL_SHARE: f32 = 0.85;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Label,
    Icon,
}

pub fn fit_for(room: f32, label_slot: f32, keep: f32) -> Fit {
    if room - label_slot >= keep {
        Fit::Label
    } else {
        Fit::Icon
    }
}

pub fn width(c: &Chrome, fit: Fit) -> f32 {
    pending(c).map_or(0.0, |_| match fit {
        Fit::Label => c.points(LABEL_SIZE) * 3.5 + 2.0 * PAD_X,
        Fit::Icon => HEIGHT,
    })
}

pub fn slot(c: &Chrome, fit: Fit) -> f32 {
    let shown = width(c, fit);
    if shown > 0.0 { shown + GAP } else { 0.0 }
}

pub fn pending(c: &Chrome) -> Option<PendingUpdate> {
    c.host.pending_update()
}

pub fn label_text(_update: &PendingUpdate) -> &'static str {
    LABEL
}

pub fn fill_progress(update: &PendingUpdate, width: f32) -> f32 {
    let stage_fraction = match update.stage {
        UpdateStage::Downloading { .. } => {
            update.progress().map_or(0.0, |p| p * DOWNLOAD_FILL_SHARE)
        }
        UpdateStage::Extracting { progress } => {
            DOWNLOAD_FILL_SHARE
                + progress.unwrap_or(0.0).clamp(0.0, 1.0) * (1.0 - DOWNLOAD_FILL_SHARE)
        }
        UpdateStage::Ready => 1.0,
        UpdateStage::Available => 0.0,
    };
    let ceiling = filled_at(1.0, width);
    LOAD_FILL_FLOOR + (ceiling - LOAD_FILL_FLOOR) * stage_fraction.clamp(0.0, 1.0)
}

pub fn glass_states(in_progress: bool) -> GlassStates {
    if in_progress {
        GlassStates::TILE
    } else {
        GlassStates {
            rest: Some(GlassState::Lit),
            lit: GlassState::Pressed,
            pressed: Some(GlassState::Active),
        }
    }
}

pub fn tip(update: &PendingUpdate) -> String {
    match update.stage {
        UpdateStage::Downloading {
            received,
            total: Some(total),
        } if total > 0 => {
            let pct = (update.progress().unwrap_or(0.0) * 100.0).round() as u8;
            let transfer = format_update_transfer(received, total, "/");
            format!("Downloading Ardia {} ({pct}% · {transfer})", update.version)
        }
        UpdateStage::Downloading { received, .. } if received > 0 => {
            format!(
                "Downloading Ardia {} ({})",
                update.version,
                format_update_bytes(received)
            )
        }
        UpdateStage::Downloading { .. } => format!("Downloading Ardia {}…", update.version),
        UpdateStage::Extracting {
            progress: Some(progress),
        } => {
            let pct = (progress.clamp(0.0, 1.0) * 100.0).round() as u8;
            format!("Preparing Ardia {} ({pct}%)", update.version)
        }
        UpdateStage::Extracting { progress: None } => {
            format!("Preparing Ardia {}…", update.version)
        }
        UpdateStage::Ready => format!("Relaunch to update to {}", update.version),
        UpdateStage::Available if update.downloaded => {
            format!("Relaunch to update to {}", update.version)
        }
        UpdateStage::Available => format!("Update to {}", update.version),
    }
}

pub fn appear_level(delta: f32) -> f32 {
    let t = delta.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn update_button(c: &Chrome, fit: Fit) -> Option<AnyElement> {
    let update = pending(c)?;
    let p = c.p;
    let radius = row_look::chrome_radius();
    let in_progress = update.in_progress();
    let glass = GlassLook::of_look(c.look).controls;
    let button_width = width(c, fit);
    let glow = row_look::glow_shadows(c.look.theme.selected_tab_glow(SelectedTabGlow::Full));
    let hairline = row_look::Hairline {
        top: p.tab_selected_border,
        bottom: p.tab_selected_border_bottom,
        width: ardia_theme::layout::sidebar::ROW_SELECTED_HAIRLINE,
    };
    let host = c.host.clone();
    let key = SharedString::from(format!("update-button-appear:{}", update.version));
    let load_id = ElementId::Name(SharedString::from(format!(
        "update-button-load:{}",
        update.version
    )));
    let label_color = if glass || in_progress {
        p.text
    } else {
        p.text_selected
    };
    let load_fill = div()
        .debug_selector(|| "update-button-progress".into())
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .overflow_hidden()
        .child(FieldLoadFill {
            id: load_id,
            loading: in_progress,
            progress: fill_progress(&update, button_width),
            width: button_width,
            height: HEIGHT,
            color: crate::content::toolbar::field_load_color(c),
            radius,
        });
    Some(
        div()
            .id("update-button")
            .debug_selector(|| "update-button".into())
            .a11y_button(tip(&update))
            .flex_none()
            .relative()
            .h(px(HEIGHT))
            .when(fit == Fit::Label, |this| {
                this.min_w(px(button_width)).px(px(PAD_X))
            })
            .when(fit == Fit::Icon, |this| this.w(px(HEIGHT)))
            .rounded(px(radius))
            .when(glass, |this| {
                this.group(GLASS_CONTROL_GROUP).child(stateful_glass(
                    c.look,
                    radius,
                    glass_states(in_progress),
                    GlassBacking::Native,
                ))
            })
            .when(!glass, |this| {
                this.bg(if in_progress {
                    p.control
                } else {
                    p.tab_selected
                })
                .active(|style| style.opacity(0.78))
            })
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(load_fill)
            .when(!glass, |this| {
                this.child(crate::sidebar::tab_row::row_hairline(hairline))
                    .when(!in_progress, |this| {
                        this.child(outer_glow(px(radius), glow))
                    })
            })
            .when(fit == Fit::Label, |this| {
                this.child(
                    div()
                        .relative()
                        .text_size(px(c.points(LABEL_SIZE)))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(label_color)
                        .whitespace_nowrap()
                        .child(label_text(&update)),
                )
            })
            .when(fit == Fit::Icon, |this| {
                this.child(div().relative().child(icon(
                    if in_progress {
                        Icon::ArrowDown
                    } else {
                        Icon::ArrowUp
                    },
                    GLYPH,
                    label_color,
                )))
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, _| {
                host.update_command(crate::host::UpdateCommand::Install);
            })
            .tooltip(tooltip(SharedString::from(tip(&update)), c.p))
            .with_animation(
                ElementId::Name(key),
                Animation::new(APPEAR),
                |button, delta| {
                    let level = appear_level(delta);
                    if level < 1.0 {
                        button.opacity(level)
                    } else {
                        button
                    }
                },
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tip_says_what_a_click_does() {
        let ready = PendingUpdate::ready("0.2.51 Nightly 2");
        assert_eq!(tip(&ready), "Relaunch to update to 0.2.51 Nightly 2");
        assert_eq!(label_text(&ready), LABEL);
        let found = PendingUpdate::available("0.2.51 Nightly 2");
        assert_eq!(tip(&found), "Update to 0.2.51 Nightly 2");
        assert_eq!(label_text(&found), LABEL);
        let downloading = PendingUpdate::downloading("0.2.53", 38_400_000, Some(91_200_000));
        assert_eq!(
            tip(&downloading),
            "Downloading Ardia 0.2.53 (42% · 38.4 / 91.2 MB)"
        );
        assert_eq!(label_text(&downloading), LABEL);
        let unknown = PendingUpdate::downloading("0.2.53", 0, None);
        assert_eq!(tip(&unknown), "Downloading Ardia 0.2.53…");
        assert_eq!(label_text(&unknown), LABEL);
        let extracting = PendingUpdate::extracting("0.2.53", Some(0.65));
        assert_eq!(tip(&extracting), "Preparing Ardia 0.2.53 (65%)");
        assert_eq!(label_text(&extracting), LABEL);
    }

    #[test]
    fn fill_progress_advances_monotonically_from_download_through_extract() {
        let width = 64.0;
        let samples = [
            PendingUpdate::downloading("0.2.53", 0, None),
            PendingUpdate::downloading("0.2.53", 0, Some(100)),
            PendingUpdate::downloading("0.2.53", 42, Some(100)),
            PendingUpdate::downloading("0.2.53", 100, Some(100)),
            PendingUpdate::extracting("0.2.53", None),
            PendingUpdate::extracting("0.2.53", Some(0.5)),
            PendingUpdate::extracting("0.2.53", Some(1.0)),
            PendingUpdate::ready("0.2.53"),
        ];
        let values: Vec<f32> = samples
            .iter()
            .map(|update| fill_progress(update, width))
            .collect();
        let ceiling = filled_at(1.0, width);
        assert!((values[0] - LOAD_FILL_FLOOR).abs() < 1e-5);
        assert!((values[6] - ceiling).abs() < 1e-5);
        assert!((values[7] - ceiling).abs() < 1e-5);
        assert!(values.windows(2).all(|w| w[1] >= w[0] - 1e-6));
        assert!(values[2] > values[1]);
        assert!(values[3] > values[2]);
        assert!(values[5] > values[4]);
        assert!(values[6] > values[5]);
    }

    #[test]
    fn glass_states_lift_when_ready_and_stay_calm_while_loading() {
        assert_eq!(glass_states(true), GlassStates::TILE);
        let ready = glass_states(false);
        assert_eq!(ready.rest, Some(GlassState::Lit));
        assert_eq!(ready.lit, GlassState::Pressed);
        assert_eq!(ready.pressed, Some(GlassState::Active));
    }

    #[test]
    fn the_label_gives_way_to_an_icon_when_the_room_runs_out() {
        assert_eq!(fit_for(200.0, 70.0, 32.0), Fit::Label);
        assert_eq!(fit_for(102.0, 70.0, 32.0), Fit::Label);
        assert_eq!(fit_for(101.0, 70.0, 32.0), Fit::Icon);
        assert_eq!(fit_for(32.0, 70.0, 0.0), Fit::Icon);
    }

    #[test]
    fn the_button_fades_in_once_with_no_overshoot() {
        let levels: Vec<f32> = (0..=20).map(|i| appear_level(i as f32 / 20.0)).collect();
        assert_eq!(levels.first(), Some(&0.0));
        assert_eq!(levels.last(), Some(&1.0));
        assert!(levels.windows(2).all(|w| w[1] >= w[0]));
        assert!(levels.iter().all(|level| (0.0..=1.0).contains(level)));
        assert_eq!(appear_level(7.0), 1.0);
    }
}
