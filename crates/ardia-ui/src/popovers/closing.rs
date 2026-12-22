use std::collections::HashMap;
use std::time::{Duration, Instant};

use ardia_state::{TabId, windows::Popover};
use gpui::Window;

use crate::primitives::tokens::{Curve, duration};
use crate::window::layout::Rect;

#[derive(Clone, Debug, PartialEq)]
pub struct SitePanel {
    pub popover: Popover,
    pub owner: TabId,
    pub anchor: Option<Rect>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SitePanelAnimation {
    Animated,
    InstantEntry,
    Still,
}

#[derive(Clone, Debug)]
struct PanelFade {
    panel: SitePanel,
    from: f32,
    to: f32,
    started: Instant,
    span: Duration,
}

impl PanelFade {
    fn start(
        panel: SitePanel,
        from: f32,
        to: f32,
        base: Duration,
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
            panel,
            from,
            to,
            started: now,
            span: Duration::from_millis(ms),
        }
    }

    fn value(&self, now: Instant, still: bool) -> f32 {
        if still || self.span.is_zero() {
            return self.to;
        }
        let t = (now.saturating_duration_since(self.started).as_secs_f32()
            / self.span.as_secs_f32())
        .clamp(0.0, 1.0);
        let eased = Curve::Enter.ease(t);
        (self.from + (self.to - self.from) * eased).clamp(0.0, 1.0)
    }

    fn running(&self, now: Instant, still: bool) -> bool {
        !still && !self.span.is_zero() && now.saturating_duration_since(self.started) < self.span
    }

    fn matches(&self, panel: &SitePanel) -> bool {
        self.panel.popover == panel.popover && self.panel.owner == panel.owner
    }
}

#[derive(Clone, Debug, Default)]
pub struct SitePanelMotion {
    active: Option<PanelFade>,
    leaving: Option<PanelFade>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SitePanelFrame {
    pub active: Option<(SitePanel, f32)>,
    pub leaving: Option<(SitePanel, f32)>,
    pub active_open: bool,
    pub running: bool,
}

impl SitePanelMotion {
    pub fn update(
        &mut self,
        shown: Option<SitePanel>,
        now: Instant,
        animation: SitePanelAnimation,
    ) -> SitePanelFrame {
        let still = animation == SitePanelAnimation::Still;
        let instant_entry = animation == SitePanelAnimation::InstantEntry;
        match (self.active.as_mut(), shown) {
            (Some(cur), Some(next)) if cur.matches(&next) => {
                if cur.to < 0.5 || (instant_entry && cur.running(now, still)) {
                    let at = cur.value(now, still);
                    *cur = PanelFade::start(
                        next,
                        at,
                        1.0,
                        duration::base(),
                        now,
                        still || instant_entry,
                    );
                } else {
                    cur.panel = next;
                }
            }
            (Some(cur), Some(next)) => {
                let recovered = self
                    .leaving
                    .as_ref()
                    .filter(|leaving| leaving.matches(&next))
                    .map_or(0.0, |leaving| leaving.value(now, still));
                let at = cur.value(now, still);
                if at > 0.0 && !still {
                    self.leaving = Some(PanelFade::start(
                        cur.panel.clone(),
                        at,
                        0.0,
                        duration::fast(),
                        now,
                        still,
                    ));
                } else {
                    self.leaving = None;
                }
                *cur = PanelFade::start(
                    next,
                    recovered,
                    1.0,
                    duration::base(),
                    now,
                    still || instant_entry,
                );
            }
            (None, Some(next)) => {
                let recovered = self
                    .leaving
                    .take_if(|leaving| leaving.matches(&next))
                    .map_or(0.0, |leaving| leaving.value(now, still));
                self.active = Some(PanelFade::start(
                    next,
                    recovered,
                    1.0,
                    duration::base(),
                    now,
                    still || instant_entry,
                ));
            }
            (Some(cur), None) => {
                if cur.to > 0.5 {
                    let at = cur.value(now, still);
                    *cur =
                        PanelFade::start(cur.panel.clone(), at, 0.0, duration::fast(), now, still);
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
                .map(|p| (p.panel.clone(), p.value(now, still))),
            leaving: self
                .leaving
                .as_ref()
                .map(|p| (p.panel.clone(), p.value(now, still))),
            active_open: self.active.as_ref().is_some_and(|fade| fade.to > 0.5),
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
    owner: Option<&TabId>,
    anchor: Option<Rect>,
    animation: SitePanelAnimation,
    now: Instant,
    window: &mut Window,
) -> SitePanelFrame {
    let shown = popover
        .filter(|p| crate::site::render::fades_when_closed(p))
        .zip(owner)
        .map(|(popover, owner)| SitePanel {
            popover: popover.clone(),
            owner: owner.clone(),
            anchor,
        });
    let animation = if crate::sidebar::motion_clock::still() {
        SitePanelAnimation::Still
    } else {
        animation
    };
    let frame = SITE_PANELS.with(|panels| {
        panels
            .borrow_mut()
            .entry(window_key.to_owned())
            .or_default()
            .update(shown, now, animation)
    });
    if frame.running {
        window.request_animation_frame();
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;
    use SitePanelAnimation::Animated;

    #[test]
    fn unanchored_zoom_reopen_recovers_the_same_tab_during_a_switch() {
        let start = Instant::now();
        let switched_at = start + Duration::from_secs(1);
        let reopened_at = switched_at + duration::fast() / 4;
        for left_anchor in [Some(Rect::new(120., 8., 20., 20.)), None] {
            for right_anchor in [Some(Rect::new(620., 8., 20., 20.)), None] {
                let left = SitePanel {
                    popover: Popover::Zoom,
                    owner: TabId::new("left"),
                    anchor: left_anchor,
                };
                let right = SitePanel {
                    popover: Popover::Zoom,
                    owner: TabId::new("right"),
                    anchor: right_anchor,
                };
                let mut motion = SitePanelMotion::default();
                motion.update(Some(left.clone()), start, Animated);
                motion.update(None, switched_at, Animated);
                motion.update(Some(right.clone()), switched_at, Animated);
                let crossing = motion.update(Some(right.clone()), reopened_at, Animated);
                let (outgoing, outgoing_progress) = crossing.leaving.unwrap();
                let (incoming, incoming_progress) = crossing.active.unwrap();
                assert_eq!(outgoing, left);
                assert_eq!(incoming, right);
                assert!(outgoing_progress > 0.0 && incoming_progress > 0.0);

                let unanchored_left = SitePanel {
                    anchor: None,
                    ..left
                };
                let reopened = motion.update(Some(unanchored_left.clone()), reopened_at, Animated);
                assert_eq!(reopened.leaving, Some((right, incoming_progress)));
                assert_eq!(reopened.active, Some((unanchored_left, outgoing_progress)));
                assert!(reopened.active_open);
            }
        }
    }

    #[test]
    fn site_controls_keep_their_latest_owner_and_anchor_when_replaced() {
        let mut motion = SitePanelMotion::default();
        let start = Instant::now();
        let moved = start + Duration::from_secs(1);
        let left = SitePanel {
            popover: Popover::SiteControls,
            owner: TabId::new("left"),
            anchor: Some(Rect::new(120., 8., 20., 20.)),
        };
        let resized = SitePanel {
            anchor: Some(Rect::new(220., 8., 20., 20.)),
            ..left.clone()
        };
        let right = SitePanel {
            owner: TabId::new("right"),
            anchor: Some(Rect::new(620., 8., 20., 20.)),
            ..left.clone()
        };
        motion.update(Some(left.clone()), start, Animated);
        let open = motion.update(Some(resized.clone()), moved, Animated);
        assert_eq!(open.active, Some((resized.clone(), 1.0)));
        let closed = motion.update(None, moved, Animated);
        assert_eq!(closed.active, Some((resized.clone(), 1.0)));
        assert!(!closed.active_open);
        let switched = motion.update(Some(right.clone()), moved, Animated);
        assert_eq!(switched.leaving, Some((resized, 1.0)));
        assert_eq!(switched.active, Some((right, 0.0)));
        assert!(switched.active_open);

        let mut zoom = SitePanelMotion::default();
        let bubble = SitePanel {
            popover: Popover::Zoom,
            anchor: None,
            ..left
        };
        zoom.update(Some(bubble.clone()), start, Animated);
        let anchored = SitePanel {
            anchor: Some(Rect::new(300., 8., 20., 20.)),
            ..bubble.clone()
        };
        let promoted = zoom.update(Some(anchored.clone()), moved, Animated);
        assert!(promoted.leaving.is_none());
        assert_eq!(promoted.active, Some((anchored, 1.0)));
        assert!(promoted.active_open);
        zoom.update(None, moved, Animated);
        let reopened = zoom.update(Some(bubble.clone()), moved, Animated);
        assert!(reopened.leaving.is_none());
        assert_eq!(reopened.active, Some((bubble, 1.0)));
        assert!(reopened.active_open);
    }
}
