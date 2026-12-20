use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use ardia_state::omnibox::suggest::Suggestion;
use gpui::{AnyElement, App, Window};

use crate::omnibox::frame::{Frame, Variant};
use crate::omnibox::{CommandPanel, view};
use crate::primitives::tokens::Curve;
use crate::sidebar::motion_clock;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drive {
    pub ms: u64,
    pub spring: Option<f32>,
}

impl Drive {
    pub const INSTANT: Drive = Drive {
        ms: 0,
        spring: None,
    };

    pub const fn timed(ms: u64) -> Drive {
        Drive { ms, spring: None }
    }

    pub const fn over(span: Duration) -> Drive {
        Drive::timed(span.as_millis() as u64)
    }

    pub const fn spring(response: f32) -> Drive {
        Drive {
            ms: 0,
            spring: Some(response),
        }
    }

    pub fn instant(self) -> bool {
        self.ms == 0 && self.spring.is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
    pub open: Drive,
    pub close: Drive,
    pub shrunk: f32,
    pub fades: bool,
    pub from_field: bool,
    pub from_edge: bool,
    pub resize: Drive,
    pub rows_in_ms: u64,
    pub rows_out_ms: u64,
}

pub const CURRENT: Spec = Spec {
    open: Drive::INSTANT,
    close: Drive::INSTANT,
    shrunk: 1.0,
    fades: false,
    from_field: false,
    from_edge: false,
    resize: Drive::INSTANT,
    rows_in_ms: 0,
    rows_out_ms: 0,
};

pub const MORPH: Spec = Spec {
    open: Drive::timed(ardia_theme::motion::COMMAND_BAR_OPEN_MS),
    close: Drive::timed(ardia_theme::motion::FAST_MS),
    from_field: true,
    resize: Drive::timed(ardia_theme::motion::FAST_MS),
    rows_out_ms: ardia_theme::motion::FAST_MS,
    ..CURRENT
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    Bar,
    Sidebar,
}

pub fn surface_of(variant: Variant) -> Surface {
    match variant {
        Variant::Dropdown => Surface::Sidebar,
        Variant::Floating | Variant::Panel | Variant::Hero => Surface::Bar,
    }
}

pub fn spec_of(variant: Variant) -> Spec {
    if variant == Variant::Floating {
        return CURRENT;
    }
    let spec = spec_for(surface_of(variant));
    if variant.hero() {
        Spec {
            resize: spec.resize,
            rows_in_ms: spec.rows_in_ms,
            rows_out_ms: spec.rows_out_ms,
            ..CURRENT
        }
    } else {
        spec
    }
}

crate::window::forget::window_state! {
    static PANELS: HashMap<ardia_state::WindowId, PanelMotion>;
}

pub(crate) fn forget_window(window: &str) {
    PANELS.with_borrow_mut(|panels| {
        panels.remove(window);
    });
}
thread_local! {
    static LOOK: RefCell<Option<Look>> = const { RefCell::new(None) };
}

pub fn spec_for(surface: Surface) -> Spec {
    match surface {
        Surface::Bar => MORPH,
        Surface::Sidebar => MORPH,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Follow {
    from: f32,
    to: f32,
    velocity: f32,
    at: Instant,
    drive: Drive,
    span: Duration,
}

pub const REST_SLOP: f32 = 0.002;

impl Follow {
    pub fn at(value: f32, now: Instant) -> Self {
        Follow {
            from: value,
            to: value,
            velocity: 0.0,
            at: now,
            drive: Drive::INSTANT,
            span: Duration::ZERO,
        }
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn value(&self, now: Instant) -> f32 {
        self.sample(now).0
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.sample(now).2
    }

    fn sample(&self, now: Instant) -> (f32, f32, bool) {
        let elapsed = now.saturating_duration_since(self.at).as_secs_f32();
        if let Some(response) = self.drive.spring {
            let w = std::f32::consts::TAU / response;
            let x0 = self.from - self.to;
            let b = self.velocity + w * x0;
            let decay = (-w * elapsed).exp();
            let x = (x0 + b * elapsed) * decay;
            let v = (self.velocity - w * b * elapsed) * decay;
            let scale = (self.from - self.to).abs().max(1.0);
            if x0 == 0.0 || x.signum() != x0.signum() || x.abs() <= REST_SLOP * scale {
                return (self.to, 0.0, false);
            }
            return (self.to + x, v, true);
        }
        if self.span.is_zero() {
            return (self.to, 0.0, false);
        }
        let progress = elapsed / self.span.as_secs_f32();
        if progress >= 1.0 {
            return (self.to, 0.0, false);
        }
        let eased = Curve::Enter.ease(progress);
        let ahead = Curve::Enter.ease((progress + 0.001).min(1.0));
        let v = (ahead - eased) * (self.to - self.from) / (0.001 * self.span.as_secs_f32());
        (self.from + (self.to - self.from) * eased, v, true)
    }

    pub fn go(&mut self, to: f32, drive: Drive, span: Duration, now: Instant) {
        if (self.to - to).abs() < f32::EPSILON {
            return;
        }
        let (value, velocity, _) = self.sample(now);
        if drive.instant() || span.is_zero() && drive.spring.is_none() {
            *self = Follow::at(to, now);
            return;
        }
        *self = Follow {
            from: value,
            to,
            velocity: if drive.spring.is_some() {
                velocity
            } else {
                0.0
            },
            at: now,
            drive,
            span,
        };
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    pub opacity: f32,
    pub radius: f32,
    pub scale: f32,
    pub dx: f32,
    pub dy: f32,
    pub clip: Option<Rect>,
    pub frame: Frame,
}

#[derive(Clone, Debug)]
pub struct ListLook {
    pub height: f32,
    pub rows_in: Option<(usize, f32)>,
    pub rows_out: Vec<Suggestion>,
    pub out_alpha: f32,
}

#[derive(Clone, Debug)]
pub struct Look {
    pub pose: Pose,
    pub list: ListLook,
    pub live: bool,
}

pub fn look() -> Option<Look> {
    LOOK.with(|l| l.borrow().clone())
}

pub fn live() -> bool {
    LOOK.with(|l| l.borrow().as_ref().is_none_or(|look| look.live))
}

struct PanelMotion {
    presence: Follow,
    field_fade_end: f32,
    list: Follow,
    rows: usize,
    rows_in: Option<(usize, Instant)>,
    rows_out: Option<(Vec<Suggestion>, Instant)>,
    was_open: bool,
    variant: Variant,
    ghost: Option<Box<CommandPanel>>,
}

fn remember_panel(slot: &mut Option<Box<CommandPanel>>, panel: &CommandPanel) {
    let ghost = slot.get_or_insert_with(|| Box::new(CommandPanel::with_input(panel.input.clone())));
    if ghost.input != panel.input {
        ghost.input.clone_from(&panel.input);
    }
    if ghost.result != panel.result {
        ghost.result.clone_from(&panel.result);
    }
    ghost.selected = panel.selected;
    ghost.scroll.clone_from(&panel.scroll);
    ghost.new_tab.clone_from(&panel.new_tab);
    ghost.placement.clone_from(&panel.placement);
    ghost.variant = panel.variant;
    if ghost.scope != panel.scope {
        ghost.scope.clone_from(&panel.scope);
    }
    if ghost.offered != panel.offered {
        ghost.offered.clone_from(&panel.offered);
    }
    ghost.incognito = panel.incognito;
    ghost.typed.clone_from(&panel.typed);
    ghost.open = true;
}

fn field_source(c: &Chrome, variant: Variant, frame: Frame) -> (Rect, f32) {
    let resting = view::panel_radius(variant);
    let strip = Rect::new(
        frame.left,
        frame.top,
        frame.width,
        view::field_height(c, variant),
    );
    match variant {
        Variant::Dropdown => view::dropdown_anchor(c).map_or((strip, resting), |anchor| {
            (
                Rect::new(
                    anchor.left,
                    anchor.top,
                    anchor.width,
                    view::dropdown_field_row(c),
                ),
                resting,
            )
        }),
        Variant::Panel => view::url_field_shape(c).unwrap_or((strip, resting)),
        Variant::Floating | Variant::Hero => (strip, resting),
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn pose(
    c: &Chrome,
    spec: Spec,
    variant: Variant,
    (shown, field_fade_end): (f32, f32),
    list_height: f32,
) -> Pose {
    let frame = view::panel_frame(c, variant, list_height > 0.0);
    let height = view::panel_height(c, variant, list_height);
    let full = Rect::new(frame.left, frame.top, frame.width, height);
    let scale = spec.shrunk + (1.0 - spec.shrunk) * shown;
    let trailing = variant == Variant::Dropdown && c.layout.trailing;
    let origin_x = match variant {
        Variant::Floating => frame.width / 2.0,
        _ if trailing => frame.width,
        _ => 0.0,
    };
    let resting = view::panel_radius(variant);
    let source = if spec.from_field {
        Some(field_source(c, variant, frame))
    } else if spec.from_edge {
        Some((Rect::new(frame.left, frame.top, frame.width, 0.0), resting))
    } else {
        None
    };
    let morph = source.filter(|_| shown < 1.0);
    let clip = morph.map(|(from, _)| {
        Rect::new(
            lerp(from.x, full.x, shown),
            lerp(from.y, full.y, shown),
            lerp(from.w, full.w, shown),
            lerp(from.h, full.h, shown),
        )
    });
    let radius = morph.map_or(resting, |(_, from)| lerp(from, resting, shown));
    let opacity = if spec.fades {
        shown
    } else if spec.from_field {
        if field_fade_end > 0.0 {
            (shown / field_fade_end).min(1.0)
        } else {
            1.0
        }
    } else if shown > 0.0 {
        1.0
    } else {
        0.0
    };
    Pose {
        opacity,
        radius,
        scale,
        dx: (1.0 - scale) * (origin_x - frame.width / 2.0),
        dy: -(1.0 - scale) * height / 2.0,
        clip,
        frame,
    }
}

fn fade_in(since: Instant, ms: u64, now: Instant) -> f32 {
    if ms == 0 {
        return 1.0;
    }
    let t = now.saturating_duration_since(since).as_secs_f32() / (ms as f32 / 1000.0);
    Curve::Enter.ease(t)
}

fn span_of(drive: Drive, distance: f32) -> Duration {
    Duration::from_secs_f32(drive.ms as f32 / 1000.0 * distance.clamp(0.0, 1.0))
}

pub fn panel_layer(
    c: &Chrome,
    panel: &CommandPanel,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    panel_layer_with_owner(c, panel, None, window, cx)
}

pub(crate) fn panel_layer_with_owner(
    c: &Chrome,
    panel: &CommandPanel,
    owner: Option<gpui::WeakEntity<()>>,
    window: &mut Window,
    _cx: &mut App,
) -> Option<AnyElement> {
    let open = panel.is_open();
    let key = c.window.id.as_str();
    let variant = if open {
        panel.variant
    } else {
        PANELS.with(|p| p.borrow().get(key).map(|m| m.variant))?
    };
    let spec = if motion_clock::still() {
        CURRENT
    } else {
        spec_of(variant)
    };
    if spec == CURRENT {
        PANELS.with(|panels| panels.borrow_mut().remove(key));
        return open.then(|| view::command_panel(c, panel));
    }
    let now = motion_clock::now();
    let room = view::list_room(c, variant, panel.compact_at_start(&c.state.settings));
    let target_list = view::list_height(c, variant, panel.result.items.len()).min(room);
    let (shown, field_fade_end, look_list, moving, ghost) = PANELS.with(|panels| {
        let mut panels = panels.borrow_mut();
        let m = panels
            .entry(c.window.id.clone())
            .or_insert_with(|| PanelMotion {
                presence: Follow::at(0.0, now),
                field_fade_end: 0.0,
                list: Follow::at(target_list, now),
                rows: panel.result.items.len(),
                rows_in: None,
                rows_out: None,
                was_open: false,
                variant,
                ghost: None,
            });
        let mut ghost = None;
        if open {
            let n = panel.result.items.len();
            let fresh = !m.was_open;
            if fresh {
                let current = m.presence.value(now);
                m.presence
                    .go(1.0, spec.open, span_of(spec.open, 1.0 - current), now);
                if current <= 0.0 || m.variant != variant {
                    m.field_fade_end = 0.0;
                    m.list = Follow::at(target_list, now);
                }
                m.rows_in = None;
                m.rows_out = None;
                m.ghost = None;
            }
            if (m.list.target() - target_list).abs() > f32::EPSILON {
                m.list.go(
                    target_list,
                    spec.resize,
                    Duration::from_millis(spec.resize.ms),
                    now,
                );
                if n > m.rows && spec.rows_in_ms > 0 && !spec.resize.instant() {
                    m.rows_in = Some((m.rows, now));
                }
                if n < m.rows && spec.rows_out_ms > 0 && !spec.resize.instant() {
                    m.rows_out = m
                        .ghost
                        .as_ref()
                        .and_then(|old| old.result.items.get(n..))
                        .map(|rows| (rows.to_vec(), now));
                    if m.rows_in.is_some_and(|(from, _)| from >= n) {
                        m.rows_in = None;
                    }
                } else if n > m.rows {
                    m.rows_out = None;
                }
            }
            m.rows = n;
            m.variant = variant;
            m.was_open = true;
            if !spec.close.instant() || (spec.rows_out_ms > 0 && !spec.resize.instant()) {
                remember_panel(&mut m.ghost, panel);
            }
        } else {
            if m.was_open {
                let current = m.presence.value(now);
                if current >= m.field_fade_end {
                    m.field_fade_end = current.min(0.4);
                }
                m.presence
                    .go(0.0, spec.close, span_of(spec.close, current), now);
                m.was_open = false;
            }
            ghost = m.ghost.take();
        }
        let shown = m.presence.value(now);
        let rows_in = m
            .rows_in
            .map(|(from, since)| (from, fade_in(since, spec.rows_in_ms, now)))
            .filter(|(_, alpha)| *alpha < 1.0);
        if rows_in.is_none() {
            m.rows_in = None;
        }
        let list_moving = m.list.moving(now);
        let (rows_out, out_alpha) = match &m.rows_out {
            Some((rows, since)) if list_moving => (
                rows.clone(),
                if spec.rows_out_ms == 0 {
                    1.0
                } else {
                    1.0 - fade_in(*since, spec.rows_out_ms, now)
                },
            ),
            _ => {
                m.rows_out = None;
                (Vec::new(), 1.0)
            }
        };
        let mut list_height = m.list.value(now).min(room);
        if open {
            let painted =
                view::list_height(c, variant, panel.result.items.len() + rows_out.len()).min(room);
            if let Some(fitted) = ardia_theme::fit::overhang(list_height, painted) {
                list_height = fitted;
                let target = m.list.target();
                m.list = Follow::at(fitted, now);
                m.list.go(
                    target,
                    spec.resize,
                    Duration::from_millis(spec.resize.ms),
                    now,
                );
            }
        }
        let list_moving = m.list.moving(now);
        let moving = m.presence.moving(now) || list_moving || rows_in.is_some();
        let look_list = ListLook {
            height: list_height,
            rows_in,
            rows_out,
            out_alpha,
        };
        let field_fade_end = m.field_fade_end;
        if !open && !m.presence.moving(now) {
            panels.remove(key);
            ghost = None;
        }
        (shown, field_fade_end, look_list, moving, ghost)
    });
    if moving {
        if let Some(owner) = owner.filter(|_| open && variant == Variant::Panel) {
            window.on_next_frame(move |_, cx| {
                let _ = owner.update(cx, |_, cx| cx.notify());
            });
        } else {
            window.request_animation_frame();
        }
    }
    let shown_panel = if open { panel } else { ghost.as_deref()? };
    if !open && shown <= 0.0 {
        return None;
    }
    let pose = pose(c, spec, variant, (shown, field_fade_end), look_list.height);
    LOOK.with(|l| {
        *l.borrow_mut() = Some(Look {
            pose,
            list: look_list,
            live: open,
        })
    });
    let element = view::command_panel(c, shown_panel);
    LOOK.with(|l| *l.borrow_mut() = None);
    if !open && let Some(ghost) = ghost {
        PANELS.with(|p| {
            if let Some(m) = p.borrow_mut().get_mut(key) {
                m.ghost = Some(ghost);
            }
        });
    }
    Some(element)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn closing_panel_reuses_unchanged_results_and_tracks_selection(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let mut panel = CommandPanel::new(cx);
            panel.result.completion = "example.org".into();
            let mut ghost = None;
            remember_panel(&mut ghost, &panel);
            let allocation = ghost.as_ref().unwrap().result.completion.as_ptr();
            panel.selected = Some(0);
            remember_panel(&mut ghost, &panel);
            let current = ghost.as_ref().unwrap();
            assert_eq!(current.result.completion.as_ptr(), allocation);
            assert_eq!(current.selected, panel.selected);
            panel.result.completion = "updated.example.org".into();
            remember_panel(&mut ghost, &panel);
            assert_eq!(ghost.unwrap().result, panel.result);
        });
    }

    #[test]
    fn a_timed_follow_reverses_from_where_it_is() {
        let start = Instant::now();
        let mut f = Follow::at(0.0, start);
        f.go(1.0, Drive::timed(140), Duration::from_millis(140), start);
        let mid = start + Duration::from_millis(50);
        let at = f.value(mid);
        assert!(at > 0.5 && at < 1.0, "{at}");
        f.go(0.0, Drive::timed(100), span_of(Drive::timed(100), at), mid);
        assert!((f.value(mid) - at).abs() < 1e-4);
        assert!(f.value(mid + Duration::from_millis(16)) < at);
        assert_eq!(f.value(mid + Duration::from_millis(200)), 0.0);
    }

    #[test]
    fn a_spring_follow_never_passes_its_target_even_when_retargeted_mid_flight() {
        let start = Instant::now();
        let mut f = Follow::at(0.0, start);
        f.go(200.0, Drive::spring(0.14), Duration::ZERO, start);
        let mid = start + Duration::from_millis(30);
        f.go(120.0, Drive::spring(0.14), Duration::ZERO, mid);
        let mut last = f.value(mid);
        for i in 1..40 {
            let v = f.value(mid + Duration::from_millis(i * 8));
            assert!(v <= 120.0 + 1e-3, "{v}");
            assert!(v >= last - 1e-3, "{v} after {last}");
            last = v;
        }
        assert_eq!(f.value(mid + Duration::from_millis(400)), 120.0);
    }

    #[test]
    fn every_animated_resize_keeps_the_rows_it_drops_painted_until_the_box_closes_over_them() {
        for variant in [
            Variant::Floating,
            Variant::Panel,
            Variant::Hero,
            Variant::Dropdown,
        ] {
            let spec = spec_of(variant);
            if !spec.resize.instant() {
                assert!(spec.rows_out_ms > 0, "{variant:?} {spec:?}");
                assert!(spec.rows_out_ms <= spec.resize.ms, "{variant:?} {spec:?}");
            }
        }
    }

    #[test]
    fn the_floating_command_bar_opens_at_full_size() {
        assert_eq!(spec_of(Variant::Floating), CURRENT);
    }

    #[test]
    fn the_variants_are_fast_and_close_faster_than_they_open() {
        {
            let spec = MORPH;
            assert!(spec.close.ms <= 100);
            if spec.open.spring.is_none() && !spec.open.instant() {
                assert!(spec.open.ms > spec.close.ms);
                assert!(spec.open.ms <= 160);
            }
            assert!(spec.resize.ms <= 160);
            assert!(spec.shrunk >= 0.95);
        }
    }
}
