use super::*;
use crate::sidebar::motion_clock;
use ardia_theme::motion::Spring;
use std::time::Instant;

pub(super) type Dots = [Option<Dot>; MAX_THEME_STOPS];

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Dot {
    pub stop: ThemeStop,
    pub opacity: f32,
}

impl Dot {
    fn hidden(self, anchor: ThemeStop) -> Self {
        Self {
            stop: ThemeStop {
                color: self.stop.color,
                ..anchor
            },
            opacity: 0.,
        }
    }

    fn mix(self, to: Self, t: f64) -> Self {
        let a = self.stop;
        let b = to.stop;
        let color = a.color.to_rgba().mix(b.color.to_rgba(), t as f32);
        Self {
            stop: ThemeStop {
                x: a.x + (b.x - a.x) * t,
                y: a.y + (b.y - a.y) * t,
                color: ThemeColor::from_rgba(color),
            },
            opacity: self.opacity + (to.opacity - self.opacity) * t as f32,
        }
    }
}

#[derive(Clone, Copy)]
struct Transition {
    from: Dot,
    to: Dot,
    spring: Spring,
    start: Instant,
}

#[derive(Default)]
struct PadMotion {
    shown: Dots,
    target: Dots,
    transitions: [Option<Transition>; MAX_THEME_STOPS],
}

pub(super) fn frame(
    id: SharedString,
    editor: &ThemeEditor,
    gesture: &Gesture,
    window: &mut Window,
    cx: &App,
) -> Dots {
    let stops = &editor.theme.look.stops;
    let target: Dots = std::array::from_fn(|i| stops.get(i).map(|&stop| Dot { stop, opacity: 1. }));
    let instant = gesture.dragging_color() || cx.reduce_motion() || motion_clock::still();
    let now = motion_clock::now_in(cx);
    window.with_global_id(id.into(), |id, window| {
        window.with_element_state(id, |state: Option<PadMotion>, window| {
            let Some(mut state) = state.filter(|_| !instant) else {
                return (
                    target,
                    PadMotion {
                        shown: target,
                        target,
                        ..Default::default()
                    },
                );
            };
            let preset = editor.start.as_ref() == Some(&editor.theme);
            for (i, &next) in target.iter().enumerate() {
                if state.target[i] != next {
                    let change = match (state.shown[i], next) {
                        (from, Some(to)) if state.target[i].is_none() && i > 0 => Some((
                            from.unwrap_or_else(|| to.hidden(stops[0])),
                            to,
                            Spring::COLOR_ENTER,
                        )),
                        (Some(from), None) if !stops.is_empty() && !stops.contains(&from.stop) => {
                            Some((from, from.hidden(stops[0]), Spring::COLOR_EXIT))
                        }
                        (Some(from), Some(to)) if preset => Some((from, to, Spring::COLOR_PRESET)),
                        _ => None,
                    };
                    state.transitions[i] = change.map(|(from, to, spring)| Transition {
                        from,
                        to,
                        spring,
                        start: now,
                    });
                }
                state.shown[i] = next;
                if let Some(motion) = state.transitions[i] {
                    let elapsed = now.saturating_duration_since(motion.start).as_secs_f64();
                    let t = motion.spring.value(elapsed, 0.);
                    if t < 0.999 && elapsed < motion.spring.response * 1.5 {
                        state.shown[i] = Some(motion.from.mix(motion.to, t));
                    } else {
                        state.transitions[i] = None;
                    }
                }
            }
            if state.transitions.iter().any(Option::is_some) {
                window.request_animation_frame();
            }
            state.target = target;
            (state.shown, state)
        })
    })
}
