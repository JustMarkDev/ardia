use std::collections::HashMap;
use std::time::{Duration, Instant};

use ardia_state::windows::Popover;
use gpui::Window;

use crate::primitives::tokens::{Curve, duration};

#[derive(Clone, Debug)]
struct PanelFade {
    popover: Popover,
    from: f32,
    to: f32,
    started: Instant,
    span: Duration,
    curve: Curve,
}

impl PanelFade {
    fn start(
        popover: Popover,
        from: f32,
        to: f32,
        base: Duration,
        curve: Curve,
        now: Instant,
        still: bool,
    ) -> Self {
        let distance = (to - from).abs();
        let ms = if still || distance < 1e-4 {
            0
        } else {
            ((base.as_millis() as f32) * distance).round().max(1.0) as u64
        };
        Self {
            popover,
            from,
            to,
            started: now,
            span: Duration::from_millis(ms),
            curve,
        }
    }

    fn value(&self, now: Instant, still: bool) -> f32 {
        if still || self.span.is_zero() {
            return self.to;
        }
        let t = (now.saturating_duration_since(self.started).as_secs_f32()
            / self.span.as_secs_f32())
        .clamp(0.0, 1.0);
        let eased = self.curve.ease(t);
        (self.from + (self.to - self.from) * eased).clamp(0.0, 1.0)
    }

    fn running(&self, now: Instant, still: bool) -> bool {
        !still && !self.span.is_zero() && now.saturating_duration_since(self.started) < self.span
    }
}

#[derive(Clone, Debug, Default)]
pub struct SitePanelMotion {
    active: Option<PanelFade>,
    leaving: Option<PanelFade>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SitePanelFrame {
    pub active: Option<(Popover, f32)>,
    pub leaving: Option<(Popover, f32)>,
    pub running: bool,
}

impl SitePanelMotion {
    pub fn update(&mut self, shown: Option<&Popover>, now: Instant, still: bool) -> SitePanelFrame {
        match (self.active.as_mut(), shown) {
            (Some(cur), Some(next)) if &cur.popover == next => {
                if cur.to < 0.5 {
                    let at = cur.value(now, still);
                    *cur = PanelFade::start(
                        next.clone(),
                        at,
                        1.0,
                        duration::base(),
                        Curve::Enter,
                        now,
                        still,
                    );
                }
            }
            (Some(cur), Some(next)) => {
                let recovered = self
                    .leaving
                    .as_ref()
                    .filter(|leaving| &leaving.popover == next)
                    .map_or(0.0, |leaving| leaving.value(now, still));
                let at = cur.value(now, still);
                if at > 0.0 && !still {
                    self.leaving = Some(PanelFade::start(
                        cur.popover.clone(),
                        at,
                        0.0,
                        duration::fast(),
                        Curve::Exit,
                        now,
                        still,
                    ));
                } else {
                    self.leaving = None;
                }
                *cur = PanelFade::start(
                    next.clone(),
                    recovered,
                    1.0,
                    duration::base(),
                    Curve::Enter,
                    now,
                    still,
                );
            }
            (None, Some(next)) => {
                let recovered = self
                    .leaving
                    .take_if(|leaving| &leaving.popover == next)
                    .map_or(0.0, |leaving| leaving.value(now, still));
                self.active = Some(PanelFade::start(
                    next.clone(),
                    recovered,
                    1.0,
                    duration::base(),
                    Curve::Enter,
                    now,
                    still,
                ));
            }
            (Some(cur), None) => {
                if cur.to > 0.5 {
                    let at = cur.value(now, still);
                    *cur = PanelFade::start(
                        cur.popover.clone(),
                        at,
                        0.0,
                        duration::fast(),
                        Curve::Exit,
                        now,
                        still,
                    );
                }
                if !cur.running(now, still) && cur.value(now, still) <= 0.0 {
                    self.active = None;
                }
            }
            (None, None) => {}
        }
        if let Some(leaving) = &self.leaving
            && !leaving.running(now, still)
            && leaving.value(now, still) <= 0.0
        {
            self.leaving = None;
        }
        let running = self.active.as_ref().is_some_and(|p| p.running(now, still))
            || self.leaving.as_ref().is_some_and(|p| p.running(now, still));
        SitePanelFrame {
            active: self
                .active
                .as_ref()
                .map(|p| (p.popover.clone(), p.value(now, still))),
            leaving: self
                .leaving
                .as_ref()
                .map(|p| (p.popover.clone(), p.value(now, still))),
            running,
        }
    }
}

crate::window::forget::window_state! {
    static SITE_PANELS: HashMap<String, SitePanelMotion>;
}

pub fn site_panels(
    window_key: &str,
    popover: Option<&Popover>,
    immediate: bool,
    now: Instant,
    window: &mut Window,
) -> SitePanelFrame {
    let shown = popover.filter(|p| crate::site::render::fades_when_closed(p));
    let still = immediate || crate::sidebar::motion_clock::still();
    let frame = SITE_PANELS.with(|panels| {
        panels
            .borrow_mut()
            .entry(window_key.to_owned())
            .or_default()
            .update(shown, now, still)
    });
    if frame.running {
        window.request_animation_frame();
    }
    frame
}
