use super::foundations::metric;
use super::*;
use crate::primitives::controls::Slider;
use crate::primitives::tokens::{Curve, duration, hover_fade};
use crate::sidebar::motion_clock;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Playback {
    started: Option<Instant>,
    position: f32,
    slow: bool,
}

impl Playback {
    fn duration(&self) -> Duration {
        if self.slow {
            duration::long() * 4
        } else {
            duration::long()
        }
    }

    fn progress(&self, now: Instant, reduced: bool) -> f32 {
        match self.started {
            Some(_) if reduced => 1.,
            Some(start) => (now.saturating_duration_since(start).as_secs_f32()
                / self.duration().as_secs_f32())
            .min(1.),
            None => self.position,
        }
    }
}

impl Gallery {
    pub(super) fn motion(&self, p: &Palette, window: &mut Window, cx: &Context<Self>) -> Div {
        let reduced = cx.reduce_motion();
        let progress = self.playback.progress(motion_clock::now_in(cx), reduced);
        if self.playback.started.is_some() && progress < 1. {
            window.request_animation_frame();
        }
        let button = PushButton::new("motion-play", "Play", p)
            .disabled(reduced)
            .on_click(cx.listener(|this, _, _, cx| {
                this.playback.started = Some(motion_clock::now_in(cx));
                cx.notify();
            }));
        let speed = Segmented::new("motion-speed", usize::from(self.playback.slow), p)
            .option("1×", None)
            .option("0.25×", None)
            .disabled(reduced)
            .on_select(cx.processor(|this, index, _, cx| {
                this.playback.slow = index == 1;
                this.playback.started = Some(motion_clock::now_in(cx));
                cx.notify();
            }));
        let percent = format!("{:.0}%", progress * 100.);
        let scrub = Slider::new("motion-scrub", progress, p)
            .keyboard("Animation progress", percent.clone())
            .on_change(cx.processor(|this, value, _, cx| {
                this.playback.started = None;
                this.playback.position = value;
                cx.notify();
            }));
        let tools = row()
            .child(button)
            .child(speed)
            .child(div().flex_1().min_w(px(120.)).child(scrub))
            .child(metric(p, percent).w(px(42.)).text_right());
        let curves = [
            ("Enter", Curve::Enter, "Reveal a surface"),
            ("Exit", Curve::Exit, "Dismiss a surface"),
            ("Move", Curve::Move, "Change position"),
            ("Fade", Curve::Fade, "Change opacity"),
            ("Linear", Curve::Linear, "Show progress"),
        ];
        let tracks = curves.map(|(name, curve, usage)| {
            let value = curve.ease(progress);
            row()
                .child(div().w(px(62.)).child(name))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(90.))
                        .h(px(space::XS))
                        .rounded_full()
                        .bg(p.control)
                        .relative()
                        .mx(px(space::M))
                        .child(
                            div()
                                .absolute()
                                .left(gpui::relative(value))
                                .top(px(-space::S))
                                .ml(px(-space::M))
                                .size(px(space::XL))
                                .rounded_full()
                                .bg(p.form_accent),
                        ),
                )
                .child(
                    metric(p, format!("{:.0}%", value * 100.))
                        .w(px(42.))
                        .text_right(),
                )
                .child(caption(p, usage).w(px(130.)))
        });
        let timing = [
            ("Instant", Duration::ZERO, "Tab hover, tab close"),
            ("Hover in", hover_fade::SHOW, "Form control highlight"),
            ("Fast", duration::FAST, "Press feedback"),
            ("Base", duration::BASE, "Small changes, floating sidebar"),
            ("Hover out", hover_fade::HIDE, "Form control fade"),
            ("Slow", duration::SLOW, "Panel transitions"),
            ("Long", duration::LONG, "Large transitions"),
        ];
        let bars = timing.map(|(name, time, usage)| {
            row()
                .child(div().w(px(84.)).child(name))
                .child(metric(p, format!("{} ms", time.as_millis())).w(px(68.)))
                .child(
                    div().flex_1().min_w(px(80.)).child(
                        div()
                            .h(px(space::M))
                            .rounded_full()
                            .bg(p.accent)
                            .w(gpui::relative(
                                time.as_secs_f32() / duration::LONG.as_secs_f32(),
                            )),
                    ),
                )
                .child(caption(p, usage).w(px(166.)))
        });
        let detail = if reduced {
            "Reduce Motion is on. Drag to inspect each curve."
        } else {
            "Play once or drag the timeline to compare curves."
        };
        stack()
            .gap(px(space::XXXL))
            .debug_selector(|| "gallery-motion".into())
            .child(group(
                p,
                "Easing",
                detail,
                stack().gap(px(space::XXXL)).child(tools).children(tracks),
            ))
            .child(group(
                p,
                "Duration",
                "Use short transitions for frequent actions",
                stack().gap(px(space::XL)).children(bars),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn component_gallery_motion_stops_and_respects_reduced_motion() {
        let start = Instant::now();
        let mut playback = Playback {
            started: Some(start),
            ..Default::default()
        };
        let halfway = start + duration::LONG / 2;
        assert_eq!(playback.progress(halfway, false), 0.5);
        assert_eq!(playback.progress(halfway, true), 1.);
        assert_eq!(playback.progress(start + duration::LONG * 2, false), 1.);
        playback.slow = true;
        assert_eq!(playback.progress(halfway, false), 0.125);
        playback.started = None;
        playback.position = 0.25;
        assert_eq!(playback.progress(halfway, true), 0.25);
    }
}
