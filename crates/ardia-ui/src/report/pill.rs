use std::sync::Arc;

use gpui::{
    Context, FontWeight, IntoElement, ParentElement, Render, Styled, Window, div, prelude::*,
};

use crate::host::UiHost;
use crate::primitives::theme_bridge::hsla;
use crate::scale::px;
use ardia_theme::tokens::{hairline, media, pill_height};

use super::format_duration;
use super::state::{RecordingState, ReportCommand};
use crate::primitives::tokens::space;

pub const HEIGHT: f32 = pill_height::BAR;
pub const STOP_HEIGHT: f32 = pill_height::CHIP;
pub const DOT: f32 = 8.0;
pub const PAD: f32 = ardia_theme::tokens::space::M;

pub fn pill_seconds(recording: &RecordingState) -> f64 {
    match recording {
        RecordingState::Recording { seconds, .. } => *seconds,
        _ => 0.0,
    }
}

pub struct RecordingPillView {
    host: Arc<dyn UiHost>,
}

impl RecordingPillView {
    pub fn new(host: Arc<dyn UiHost>) -> Self {
        RecordingPillView { host }
    }
}

impl Render for RecordingPillView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let seconds = self
            .host
            .report()
            .map_or(0.0, |view| pill_seconds(&view.recording));
        let host = Arc::clone(&self.host);
        let white = hsla(media::FOREGROUND);
        div()
            .debug_selector(|| "report-recording-pill".into())
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .h(px(HEIGHT))
                    .pl(px(14.))
                    .pr(px(space::XS))
                    .flex()
                    .items_center()
                    .gap(px(space::ML))
                    .rounded_full()
                    .bg(hsla(media::HUD))
                    .border(px(hairline::PANEL))
                    .border_color(hsla(media::HUD_BORDER))
                    .text_size(px(crate::primitives::tokens::type_size::body()))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(white)
                    .child(
                        div()
                            .size(px(DOT))
                            .rounded_full()
                            .bg(hsla(media::RECORDING)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S))
                            .child(crate::i18n::t("Recording"))
                            .child(
                                div()
                                    .text_color(hsla(media::HUD_SECONDARY))
                                    .child(format_duration(seconds)),
                            ),
                    )
                    .child(
                        crate::primitives::controls::media_action(
                            "report-recording-stop",
                            "Stop",
                            STOP_HEIGHT,
                            move |_, _, _| host.report_command(ReportCommand::StopRecording),
                        )
                        .child(
                            div()
                                .size(px(DOT))
                                .rounded(px(ardia_theme::tokens::radius::badge().min(DOT / 4.)))
                                .bg(white),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(crate::i18n::t("Stop")),
                        ),
                    ),
            )
            .p(px(PAD))
    }
}
