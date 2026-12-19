pub mod hold;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Element, ElementId, Entity, EntityId,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, Render, StyleRefinement,
    Window,
};

pub use hold::{Hold, RECHECK_MS, Wake};

const RECHECK: Duration = Duration::from_millis(RECHECK_MS);

type Draw<P> = fn(&P, &mut Window, &mut App) -> AnyElement;

thread_local! {
    static RECHECKS: RefCell<HashMap<EntityId, (Instant, u64)>> = RefCell::new(HashMap::new());
    static NEXT_RECHECK: Cell<u64> = const { Cell::new(0) };
}

pub fn gesturing(window: &Window) -> bool {
    window.holds_interactive_motion()
}

#[track_caller]
pub fn frame(window: &mut Window, cx: &mut App) {
    if gesturing(window) {
        recheck(window.current_view(), RECHECK, window, cx);
    } else {
        window.request_animation_frame();
    }
}

pub fn recheck(view: EntityId, after: Duration, window: &mut Window, cx: &mut App) {
    if !window.is_visible() {
        return;
    }
    let deadline = crate::sidebar::motion_clock::now() + after;
    let Some(generation) = RECHECKS.with_borrow_mut(|pending| {
        if pending.get(&view).is_some_and(|(due, _)| *due <= deadline) {
            return None;
        }
        let generation = NEXT_RECHECK.with(|next| next.replace(next.get().wrapping_add(1)));
        pending.insert(view, (deadline, generation));
        Some(generation)
    }) else {
        return;
    };
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(after).await;
            let current = RECHECKS.with_borrow_mut(|pending| {
                let current = pending.get(&view).is_some_and(|(_, at)| *at == generation);
                if current {
                    pending.remove(&view);
                }
                current
            });
            if current {
                let _ = cx.update(|window, cx| {
                    if window.is_visible() {
                        cx.notify(view);
                    }
                });
            }
        })
        .detach();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    origin: Option<Instant>,
    started: Instant,
    hold: Hold<Duration>,
    shown: Duration,
}

impl Clock {
    pub fn new(origin: Option<Instant>, now: Instant) -> Self {
        let started = origin.unwrap_or(now);
        Clock {
            origin,
            started,
            hold: Hold::Running,
            shown: now.saturating_duration_since(started),
        }
    }

    pub fn tick(&mut self, origin: Option<Instant>, now: Instant, gesturing: bool) -> Duration {
        if origin != self.origin {
            *self = Clock::new(origin, now);
        }
        let raw = now.saturating_duration_since(self.started);
        let step = match (self.hold, gesturing) {
            (Hold::Running, true) => self.hold.step(self.shown, true),
            _ => self.hold.step(raw, gesturing),
        };
        if step.resumed {
            self.started = now.checked_sub(step.elapsed).unwrap_or(now);
        }
        self.hold = step.hold;
        self.shown = step.elapsed;
        step.elapsed
    }
}

fn elapsed(id: ElementId, origin: Option<Instant>, window: &mut Window, cx: &mut App) -> Duration {
    let now = crate::sidebar::motion_clock::now();
    let held = gesturing(window);
    let clock = window.use_keyed_state(id, cx, |_, _| Clock::new(origin, now));
    clock.update(cx, |clock, _| clock.tick(origin, now, held))
}

#[track_caller]
pub fn looping(
    id: impl Into<ElementId>,
    origin: Option<Instant>,
    window: &mut Window,
    cx: &mut App,
) -> Duration {
    if cx.reduce_motion() {
        return Duration::ZERO;
    }
    let elapsed = elapsed(id.into(), origin, window, cx);
    frame(window, cx);
    elapsed
}

pub fn stepping(
    id: impl Into<ElementId>,
    step: Duration,
    window: &mut Window,
    cx: &mut App,
) -> Duration {
    if cx.reduce_motion() || step.is_zero() {
        return Duration::ZERO;
    }
    let elapsed = elapsed(id.into(), None, window, cx);
    recheck(
        window.current_view(),
        stepped_wake(elapsed, step, gesturing(window)),
        window,
        cx,
    );
    elapsed
}

pub fn stepped_wake(elapsed: Duration, step: Duration, gesturing: bool) -> Duration {
    if gesturing {
        RECHECK
    } else {
        until_next_step(elapsed, step)
    }
}

pub fn until_next_step(elapsed: Duration, step: Duration) -> Duration {
    let step_ns = step.as_nanos().max(1);
    let into = elapsed.as_nanos() % step_ns;
    Duration::from_nanos(u64::try_from(step_ns - into).unwrap_or(u64::MAX))
}

pub fn phase(elapsed: Duration, period: Duration) -> f32 {
    if period.is_zero() {
        return 0.0;
    }
    (elapsed.as_secs_f64() / period.as_secs_f64()).fract() as f32
}

pub struct Ambient<P> {
    props: P,
    draw: Draw<P>,
}

impl<P: 'static> Render for Ambient<P> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.isolate_view(cx.weak_entity());
        (self.draw)(&self.props, window, cx)
    }
}

pub struct Isolated<P> {
    id: ElementId,
    style: StyleRefinement,
    props: Option<P>,
    draw: Draw<P>,
    child: Option<AnyElement>,
}

pub fn isolated<P: Clone + PartialEq + 'static>(
    id: impl Into<ElementId>,
    style: StyleRefinement,
    props: P,
    draw: Draw<P>,
) -> Isolated<P> {
    Isolated {
        id: id.into(),
        style,
        props: Some(props),
        draw,
        child: None,
    }
}

impl<P: Clone + PartialEq + 'static> Isolated<P> {
    fn view(
        &mut self,
        id: &GlobalElementId,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Ambient<P>>> {
        let props = self.props.take()?;
        let draw = self.draw;
        let (view, changed) =
            window.with_element_state(id, |kept: Option<(Entity<Ambient<P>>, P)>, _| match kept {
                Some((view, shown)) if shown == props => ((view.clone(), None), (view, shown)),
                Some((view, _)) => ((view.clone(), Some(props.clone())), (view, props)),
                None => {
                    let view = cx.new(|_| Ambient {
                        props: props.clone(),
                        draw,
                    });
                    ((view.clone(), None), (view, props))
                }
            });
        if let Some(props) = changed {
            view.update(cx, |ambient, _| ambient.props = props);
            window.invalidate_view_cache(view.entity_id());
        }
        Some(view)
    }
}

impl<P: Clone + PartialEq + 'static> Element for Isolated<P> {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = self.style.clone();
        let mut child = id.and_then(|id| self.view(id, window, cx)).map_or_else(
            || gpui::Empty.into_any_element(),
            |view| view.cached(style).into_any_element(),
        );
        let layout = child.request_layout(window, cx);
        self.child = Some(child);
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if let Some(child) = self.child.as_mut() {
            child.prepaint(window, cx);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = self.child.as_mut() {
            child.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loop_clock_freezes_through_a_gesture_and_resumes_without_a_jump() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut clock = Clock::new(None, start);
        let ms = Duration::from_millis;
        assert_eq!(clock.tick(None, at(400), false), ms(400));
        assert_eq!(clock.tick(None, at(500), true), ms(400));
        assert_eq!(clock.tick(None, at(2_000), true), ms(400));
        assert_eq!(clock.tick(None, at(2_008), false), ms(400));
        assert_eq!(clock.tick(None, at(2_108), false), ms(500));
    }

    #[test]
    fn a_new_origin_restarts_the_loop_even_mid_gesture() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut clock = Clock::new(Some(start), start);
        let ms = Duration::from_millis;
        assert_eq!(clock.tick(Some(start), at(300), true), Duration::ZERO);
        assert_eq!(clock.tick(Some(at(900)), at(1_000), true), ms(100));
        assert_eq!(clock.tick(Some(at(900)), at(1_500), false), ms(100));
        assert_eq!(clock.tick(Some(at(900)), at(1_600), false), ms(200));
    }

    #[test]
    fn a_gesture_holds_the_step_last_shown_even_when_its_first_draw_lands_past_a_boundary() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let step = Duration::from_millis(1_000);
        let shown_step = |elapsed: Duration| elapsed.as_millis() / step.as_millis();
        let mut clock = Clock::new(None, start);
        let before = clock.tick(None, at(900), false);
        assert_eq!(shown_step(before), 0);
        let held = clock.tick(None, at(1_000), true);
        assert_eq!(shown_step(held), 0, "the switch due mid-gesture waits");
        assert_eq!(
            stepped_wake(held, step, true),
            RECHECK,
            "and the held clock rechecks at the gesture pace"
        );
        assert_eq!(clock.tick(None, at(3_000), true), held);
        assert_eq!(clock.tick(None, at(3_050), false), held);
        assert_eq!(
            shown_step(clock.tick(None, at(3_150), false)),
            1,
            "the switch plays once the gesture ends"
        );
    }

    #[test]
    fn a_stepped_clock_frozen_just_before_a_boundary_rechecks_at_the_gesture_pace() {
        let step = Duration::from_millis(900);
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut clock = Clock::new(None, start);
        let shown = clock.tick(None, at(899), false);
        assert_eq!(until_next_step(shown, step), Duration::from_millis(1));
        let held = clock.tick(None, at(900), true);
        assert_eq!(held, Duration::from_millis(899));
        for _ in 0..3 {
            assert_eq!(stepped_wake(held, step, true), RECHECK);
        }
        assert_eq!(
            stepped_wake(held, step, false),
            Duration::from_millis(1),
            "once the gesture ends the switch is due right away"
        );
    }

    #[test]
    fn a_stepped_loop_wakes_at_the_next_step_boundary() {
        let step = Duration::from_millis(1_000);
        assert_eq!(until_next_step(Duration::ZERO, step), step);
        assert_eq!(
            until_next_step(Duration::from_millis(2_250), step),
            Duration::from_millis(750)
        );
        assert_eq!(until_next_step(Duration::from_millis(3_000), step), step);
    }

    #[test]
    fn phase_wraps_each_period_and_a_zero_period_stays_put() {
        let period = Duration::from_millis(1_000);
        assert_eq!(phase(Duration::ZERO, period), 0.0);
        assert!((phase(Duration::from_millis(2_250), period) - 0.25).abs() < 1e-6);
        assert_eq!(phase(Duration::from_millis(5), Duration::ZERO), 0.0);
    }
}
