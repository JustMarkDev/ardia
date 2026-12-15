use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use ardia_state::TabId;
use ardia_theme::motion::CubicBezier;
use gpui::{
    App, Bounds, Hsla, InteractiveElement, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, StatefulInteractiveElement, Styled, Window, canvas, div, prelude::*,
    relative,
};

use crate::host::UiHost;
use crate::icon_picker::symbols::{SymbolWeight, symbol};
use crate::look::Palette;
use crate::media::mini_player::MediaTokens;
use crate::media::session::{
    MediaAction, VOLUME_STEP, keyed_volume, shown_volume, volume_level, volume_step,
};
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::{focus_ring, keyboard_focus, tooltip};
use crate::scale::px;

const BAR: f32 = 6.0;
const PILL_TRAIL: f32 = 0.4;

#[derive(Clone, Debug, Default)]
struct VolumeState {
    bounds: Bounds<Pixels>,
    drag: Option<f64>,
    tab: Option<TabId>,
    restore: Option<f64>,
    focused: bool,
}

crate::window::forget::window_state! {
    static VOLUMES: HashMap<String, VolumeState> where owned;
    static DRAG_HOSTS: HashMap<String, Arc<dyn UiHost>> where owned;
}

fn state_of(key: &str) -> VolumeState {
    VOLUMES.with(|v| v.borrow().get(key).cloned().unwrap_or_default())
}

fn update(key: &str, change: impl FnOnce(&mut VolumeState)) {
    VOLUMES.with(|v| change(v.borrow_mut().entry(key.to_owned()).or_default()));
}

pub fn volume_dragging(key: &str) -> bool {
    state_of(key).drag.is_some()
}

pub fn held_under(owner: &str) -> bool {
    let prefix = format!("{owner}:");
    VOLUMES.with(|v| {
        v.borrow()
            .iter()
            .any(|(key, state)| key.starts_with(&prefix) && (state.drag.is_some() || state.focused))
    })
}

pub fn release_under(owner: &str) {
    let prefix = format!("{owner}:");
    release_where(|key| key.starts_with(&prefix));
    prune_pills(owner, |_| false);
}

pub fn release(key: &str) {
    release_where(|at| at == key);
    prune_pills(key, |_| false);
}

fn release_where(matches: impl Fn(&str) -> bool) {
    let dropped: Vec<(String, VolumeState)> = VOLUMES.with(|v| {
        v.borrow_mut()
            .iter_mut()
            .filter(|(key, _)| matches(key))
            .map(|(key, state)| {
                let held = state.clone();
                state.drag = None;
                state.tab = None;
                state.restore = None;
                state.focused = false;
                (key.clone(), held)
            })
            .collect()
    });
    for (key, held) in dropped {
        let host = DRAG_HOSTS.with(|hosts| hosts.borrow_mut().remove(&key));
        if let (Some(host), Some(level), Some(tab)) = (host, held.drag, held.tab)
            && level <= 0.0
        {
            set_volume(&host, &tab, level, true, held.restore);
        }
    }
}

pub fn note_focus(key: &str, focused: bool) -> bool {
    VOLUMES.with(|v| {
        let mut volumes = v.borrow_mut();
        let state = volumes.entry(key.to_owned()).or_default();
        let changed = state.focused != focused;
        state.focused = focused;
        changed
    })
}

pub fn end_drag(key: &str) {
    DRAG_HOSTS.with(|hosts| hosts.borrow_mut().remove(key));
    VOLUMES.with(|v| {
        if let Some(state) = v.borrow_mut().get_mut(key) {
            state.drag = None;
            state.tab = None;
            state.restore = None;
        }
    });
}

fn owned(key: &str, window: &str) -> bool {
    crate::media::mini_player::player_of(key, window)
}

fn level_at(bounds: Bounds<Pixels>, x: Pixels) -> f64 {
    let width = f64::from(f32::from(bounds.size.width)).max(1.0);
    let raw = (f64::from(f32::from(x)) - f64::from(f32::from(bounds.origin.x))) / width;
    (raw.clamp(0.0, 1.0) * 100.0).round() / 100.0
}

pub fn set_volume(
    host: &Arc<dyn UiHost>,
    tab: &TabId,
    level: f64,
    settled: bool,
    restore: Option<f64>,
) {
    let state = host.store().snapshot();
    let Some(listed) = state.tab(tab.as_str()) else {
        return;
    };
    let silenced = ardia_state::mute::silenced(&state, listed);
    let step = volume_step(level, silenced, settled, restore);
    if let Some(volume) = step.volume {
        host.send(crate::HostCommand::Media(
            tab.clone(),
            MediaAction::SetVolume(volume),
        ));
    }
    if let Some(mute) = step.mute {
        for action in ardia_state::mute::set_silenced(&state, listed, mute) {
            host.dispatch(action);
        }
    }
}

fn raises(key: &str) -> bool {
    matches!(key, "right" | "up" | "pageup")
}

fn unsilence(host: &Arc<dyn UiHost>, tab: &TabId) {
    let state = host.store().snapshot();
    let Some(listed) = state.tab(tab.as_str()) else {
        return;
    };
    for action in ardia_state::mute::set_silenced(&state, listed, false) {
        host.dispatch(action);
    }
}

pub const PILL_OPEN_MS: f32 = 160.0;
pub const PILL_CLOSE_MS: f32 = 140.0;
const PILL_SURFACE_FADE: f32 = 0.35;
const PILL_SLIDER_FROM: f32 = 0.25;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PillMotion {
    tab: Option<TabId>,
    hovered: bool,
    bounds: Bounds<Pixels>,
    from: f32,
    to: f32,
    started: Option<Instant>,
    span_ms: f32,
}

fn elapsed_ms(since: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(since).as_secs_f32() * 1000.0
}

fn pill_ease(t: f32) -> f32 {
    CubicBezier::EASE_OUT_CUBIC.ease(f64::from(t.clamp(0.0, 1.0))) as f32
}

impl PillMotion {
    pub fn openness(&self, now: Instant) -> f32 {
        let Some(started) = self.started else {
            return self.to;
        };
        if self.span_ms <= 0.0 {
            return self.to;
        }
        let t = elapsed_ms(started, now) / self.span_ms;
        self.from + (self.to - self.from) * pill_ease(t)
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.started
            .is_some_and(|at| self.span_ms > 0.0 && elapsed_ms(at, now) < self.span_ms)
    }

    pub fn aim(&mut self, open: bool, now: Instant) {
        let to = if open { 1.0 } else { 0.0 };
        if self.to == to {
            return;
        }
        let current = self.openness(now).clamp(0.0, 1.0);
        let span = if open { PILL_OPEN_MS } else { PILL_CLOSE_MS };
        self.from = current;
        self.to = to;
        self.started = Some(now);
        self.span_ms = if crate::sidebar::motion_clock::still() {
            0.0
        } else {
            span * (to - current).abs()
        };
    }

    pub fn hovered(&self) -> bool {
        self.hovered
    }
}

crate::window::forget::window_state! {
    static PILLS: HashMap<String, PillMotion> where owned;
}

pub fn pill_key(key: &str, tab: &TabId) -> String {
    format!("{key}:volume:{tab}")
}

fn with_pill<R>(key: &str, tab: &TabId, change: impl FnOnce(&mut PillMotion) -> R) -> R {
    PILLS.with(|pills| {
        let mut pills = pills.borrow_mut();
        let motion = pills.entry(pill_key(key, tab)).or_default();
        motion.tab.get_or_insert_with(|| tab.clone());
        change(motion)
    })
}

pub fn pill_motion(key: &str, tab: &TabId) -> PillMotion {
    PILLS.with(|pills| {
        pills
            .borrow()
            .get(&pill_key(key, tab))
            .cloned()
            .unwrap_or_default()
    })
}

pub fn pill_openness(key: &str, tab: &TabId, now: Instant) -> f32 {
    pill_motion(key, tab).openness(now).clamp(0.0, 1.0)
}

pub fn pill_held(key: &str, tab: &TabId) -> bool {
    let state = state_of(key);
    pill_motion(key, tab).hovered || (state.drag.is_some() && state.tab.as_ref() == Some(tab))
}

pub fn hover_pill(key: &str, tab: &TabId, hovered: bool, now: Instant) {
    with_pill(key, tab, |motion| {
        motion.hovered = hovered;
        if hovered && motion.to < 1.0 {
            ardia_telemetry::counts::count("media_volume_pill_opens");
        }
        motion.aim(hovered, now);
    });
}

fn release_other_pills(key: &str, tab: &TabId, now: Instant) {
    let prefix = format!("{key}:volume:");
    PILLS.with(|pills| {
        for (at, motion) in pills.borrow_mut().iter_mut() {
            if at.starts_with(&prefix) && motion.tab.as_ref() != Some(tab) {
                motion.hovered = false;
                motion.aim(false, now);
            }
        }
    });
}

pub fn prune_pills(owner: &str, live: impl Fn(&TabId) -> bool) {
    let prefix = format!("{owner}:");
    PILLS.with(|pills| {
        pills.borrow_mut().retain(|at, motion| {
            !at.starts_with(&prefix) || motion.tab.as_ref().is_some_and(&live)
        });
    });
}

pub fn kept_pills(owner: &str) -> usize {
    let prefix = format!("{owner}:");
    PILLS.with(|pills| {
        pills
            .borrow()
            .keys()
            .filter(|at| at.starts_with(&prefix))
            .count()
    })
}

pub struct PillLook {
    pub side: f32,
    pub glyph: f32,
    pub icon: Hsla,
    pub rest_alpha: f32,
    pub surface: Hsla,
    pub pressed: Hsla,
    pub ring: Hsla,
}

pub type PillAction = dyn Fn(&mut Window, &mut App);

#[derive(IntoElement)]
pub struct VolumePill {
    pub host: Arc<dyn UiHost>,
    pub key: String,
    pub selector: &'static str,
    pub tab: TabId,
    pub page_volume: Option<f64>,
    pub silenced: bool,
    pub enabled: bool,
    pub tokens: MediaTokens,
    pub look: PillLook,
    pub palette: Palette,
    pub mute_id: String,
    pub mute_tip: &'static str,
    pub on_mute: Box<PillAction>,
    pub hold: Box<dyn Fn(bool) -> bool>,
    pub on_release: Option<std::rc::Rc<PillAction>>,
}

impl RenderOnce for VolumePill {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let host = &self.host;
        let key = self.key;
        let look = self.look;
        let id = gpui::ElementId::from(gpui::SharedString::from(format!("{key}:volume")));
        let focus = keyboard_focus(&id, true, window, cx);
        let focused = focus.is_focused(window);
        if (self.hold)(focused) {
            window.request_animation_frame();
            if let Some(release) = self.on_release.clone().filter(|_| !focused) {
                window.defer(cx, move |window, cx| release(window, cx));
            }
        }
        let state = state_of(&key);
        let dragging_here = state.drag.is_some() && state.tab.as_ref() == Some(&self.tab);
        if state.drag.is_some() && !dragging_here {
            end_drag(&key);
        }
        let now = crate::sidebar::motion_clock::now();
        release_other_pills(&key, &self.tab, now);
        let pointer = window.mouse_position();
        let (open, moving, hovered) = with_pill(&key, &self.tab, |motion| {
            motion.hovered = motion.hovered && motion.bounds.contains(&pointer);
            let want = (self.enabled && motion.hovered) || dragging_here || focused;
            motion.aim(want, now);
            (
                motion.openness(now).clamp(0.0, 1.0),
                motion.moving(now),
                motion.hovered,
            )
        });
        if moving {
            window.request_animation_frame();
        }
        let reported = shown_volume(self.page_volume, self.silenced);
        let shown = if dragging_here {
            state.drag.unwrap_or(reported)
        } else {
            reported
        };
        let percent = (shown * 100.0).round();
        let lit = dragging_here || (self.enabled && hovered) || focused;
        let fill = if lit {
            self.tokens.hover_fill
        } else {
            self.tokens.fill
        };
        let surface_alpha = if lit {
            1.0
        } else {
            (open / PILL_SURFACE_FADE).clamp(0.0, 1.0)
        };
        let slider_alpha = ((open - PILL_SLIDER_FROM) / (1.0 - PILL_SLIDER_FROM)).clamp(0.0, 1.0);
        let keys = KeyHandler {
            host: Arc::clone(host),
            tab: self.tab.clone(),
        };
        let increment = keys.clone();
        let decrement = keys.clone();
        let record = key.clone();
        let drag_key = key.clone();
        let hover_key = key.clone();
        let hover_tab = self.tab.clone();
        let press_key = key.clone();
        let press_host = Arc::clone(host);
        let press_tab = self.tab.clone();
        let commit_host = Arc::clone(host);
        let commit_tab = self.tab.clone();
        let released = self.on_release.clone();
        let page_volume = self.page_volume;
        let side = look.side;
        let bar = BAR.min(side / 3.0);
        let selector = self.selector;
        let track = div()
            .debug_selector(move || format!("{selector}-volume-track"))
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(side))
            .child(
                canvas(
                    move |bounds, _, _| update(&record, |s| s.bounds = bounds),
                    move |_, _, window, _| {
                        if state_of(&drag_key).drag.is_none() {
                            return;
                        }
                        let move_key = drag_key.clone();
                        let move_host = Arc::clone(&commit_host);
                        let move_tab = commit_tab.clone();
                        let move_released = released.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase != gpui::DispatchPhase::Capture {
                                return;
                            }
                            let state = state_of(&move_key);
                            if state.drag.is_none() || state.tab.as_ref() != Some(&move_tab) {
                                return;
                            }
                            if !event.dragging() {
                                end_drag(&move_key);
                                if let Some(level) = state.drag.filter(|level| *level <= 0.0) {
                                    set_volume(&move_host, &move_tab, level, true, state.restore);
                                }
                                ardia_telemetry::counts::count("sidebar_player_volume_changes");
                                if let Some(release) = &move_released {
                                    release(window, cx);
                                }
                                window.refresh();
                                return;
                            }
                            let level = level_at(state.bounds, event.position.x);
                            if state.drag != Some(level) {
                                update(&move_key, |s| s.drag = Some(level));
                                set_volume(&move_host, &move_tab, level, false, state.restore);
                            }
                            window.refresh();
                        });
                        let up_key = drag_key.clone();
                        let up_host = Arc::clone(&commit_host);
                        let up_tab = commit_tab.clone();
                        let up_released = released.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                            if phase != gpui::DispatchPhase::Capture {
                                return;
                            }
                            let state = state_of(&up_key);
                            if state.drag.is_none() || state.tab.as_ref() != Some(&up_tab) {
                                return;
                            }
                            let level = level_at(state.bounds, event.position.x);
                            end_drag(&up_key);
                            if level <= 0.0 || state.drag != Some(level) {
                                set_volume(&up_host, &up_tab, level, true, state.restore);
                            }
                            ardia_telemetry::counts::count("sidebar_player_volume_changes");
                            if let Some(release) = &up_released {
                                release(window, cx);
                            }
                            window.refresh();
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px((side - bar) / 2.0))
                    .h(px(bar))
                    .rounded(px(bar / 2.0))
                    .bg(self.tokens.track)
                    .overflow_hidden()
                    .child(
                        div()
                            .debug_selector(move || format!("{selector}-volume-fill"))
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(relative(shown as f32))
                            .rounded(px(bar / 2.0))
                            .bg(fill),
                    ),
            );
        let slider = div()
            .id(id)
            .debug_selector(move || format!("{selector}-volume"))
            .a11y(Role::Slider, "Volume")
            .aria_numeric_value(percent)
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(100.0)
            .aria_numeric_value_step(VOLUME_STEP * 100.0)
            .aria_value(format!("{percent}%"))
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(side))
            .mr(px((side * PILL_TRAIL).round()))
            .flex()
            .flex_row()
            .items_center()
            .opacity(slider_alpha)
            .track_focus(&focus)
            .on_key_down(move |event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                if keys.press(event.keystroke.key.as_str()) {
                    cx.stop_propagation();
                    window.refresh();
                }
            })
            .on_a11y_action(gpui::AccessibleAction::Increment, move |_, window, _| {
                if increment.press("right") {
                    window.refresh();
                }
            })
            .on_a11y_action(gpui::AccessibleAction::Decrement, move |_, window, _| {
                if decrement.press("left") {
                    window.refresh();
                }
            })
            .child(track)
            .when(focused, |this| {
                this.child(focus_ring(look.ring, side / 2.0, false))
            })
            .when(!self.enabled, |this| {
                this.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            })
            .when(self.enabled, |this| {
                this.cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                        let bounds = state_of(&press_key).bounds;
                        let level = level_at(bounds, event.position.x);
                        update(&press_key, |s| {
                            s.drag = Some(level);
                            s.tab = Some(press_tab.clone());
                            s.restore = page_volume.and_then(volume_level);
                        });
                        DRAG_HOSTS.with(|hosts| {
                            hosts
                                .borrow_mut()
                                .insert(press_key.clone(), Arc::clone(&press_host))
                        });
                        set_volume(&press_host, &press_tab, level, false, page_volume);
                        window.refresh();
                    })
            });
        let on_mute = self.on_mute;
        let mute_selector = self.mute_id.clone();
        let glyph_alpha = if lit {
            1.0
        } else {
            look.rest_alpha + (1.0 - look.rest_alpha) * open
        };
        let pressed = look.pressed;
        let mute = div()
            .id(gpui::SharedString::from(self.mute_id))
            .a11y_button(self.mute_tip)
            .aria_disabled(!self.enabled)
            .debug_selector(move || mute_selector)
            .flex_none()
            .size(px(side))
            .rounded(px(side / 2.0))
            .flex()
            .items_center()
            .justify_center()
            .when(self.enabled, |this| {
                this.active(move |s| s.bg(pressed))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        on_mute(window, cx);
                        window.refresh();
                    })
            })
            .when(self.enabled, |this| {
                this.tooltip(tooltip(self.mute_tip.into(), &self.palette))
            })
            .child(div().opacity(glyph_alpha).child(symbol(
                host.as_ref(),
                if self.silenced {
                    "speaker.slash.fill"
                } else {
                    "speaker.wave.2.fill"
                },
                look.glyph,
                side,
                SymbolWeight::Regular,
                look.icon,
            )));
        let enabled = self.enabled;
        let bounds_key = key.clone();
        let bounds_tab = self.tab.clone();
        let move_key = key.clone();
        let move_tab = self.tab.clone();
        div()
            .id(gpui::SharedString::from(format!(
                "{key}:volume-pill:{}",
                self.tab
            )))
            .debug_selector(move || format!("{selector}-volume-pill"))
            .absolute()
            .left_0()
            .top_0()
            .h(px(side))
            .w(relative(open))
            .min_w(px(side))
            .rounded(px(side / 2.0))
            .bg(look.surface.opacity(surface_alpha))
            .flex()
            .flex_row()
            .items_center()
            .on_hover(move |hovered, window, _| {
                if enabled || !*hovered {
                    hover_pill(
                        &hover_key,
                        &hover_tab,
                        *hovered,
                        crate::sidebar::motion_clock::now(),
                    );
                    window.refresh();
                }
            })
            .when(enabled, |this| {
                this.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            })
            .on_mouse_move(move |_, window, _| {
                if enabled && !pill_motion(&move_key, &move_tab).hovered() {
                    hover_pill(
                        &move_key,
                        &move_tab,
                        true,
                        crate::sidebar::motion_clock::now(),
                    );
                    window.refresh();
                }
            })
            .child(
                canvas(
                    move |bounds, _, _| with_pill(&bounds_key, &bounds_tab, |m| m.bounds = bounds),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(mute)
            .child(slider)
    }
}

#[derive(Clone)]
struct KeyHandler {
    host: Arc<dyn UiHost>,
    tab: TabId,
}

impl KeyHandler {
    fn press(&self, key: &str) -> bool {
        let silenced = {
            let state = self.host.store().snapshot();
            state
                .tab(self.tab.as_str())
                .is_some_and(|t| ardia_state::mute::silenced(&state, t))
        };
        if silenced && raises(key) {
            unsilence(&self.host, &self.tab);
            ardia_telemetry::counts::count("sidebar_player_volume_changes");
            return true;
        }
        let page_volume = self
            .host
            .media_session(&self.tab)
            .and_then(|session| session.now.volume);
        let Some(level) = keyed_volume(shown_volume(page_volume, silenced), key) else {
            return false;
        };
        set_volume(&self.host, &self.tab, level, true, None);
        ardia_telemetry::counts::count("sidebar_player_volume_changes");
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn the_pill_opens_and_closes_with_a_monotone_ease_that_never_overshoots() {
        let start = Instant::now();
        let mut motion = PillMotion::default();
        motion.aim(true, start);
        let mut last = 0.0;
        for ms in (0..=PILL_OPEN_MS as u64).step_by(8) {
            let open = motion.openness(at(start, ms));
            assert!((0.0..=1.0).contains(&open), "{open} at {ms} ms");
            assert!(open >= last, "opening never steps back");
            last = open;
        }
        assert_eq!(motion.openness(at(start, PILL_OPEN_MS as u64)), 1.0);
        assert!(!motion.moving(at(start, PILL_OPEN_MS as u64 + 1)));
        let closed_from = at(start, 400);
        motion.aim(false, closed_from);
        let mut last = 1.0;
        for ms in (0..=PILL_CLOSE_MS as u64).step_by(8) {
            let open = motion.openness(at(closed_from, ms));
            assert!((0.0..=1.0).contains(&open));
            assert!(open <= last, "closing never steps back");
            last = open;
        }
        assert_eq!(motion.openness(at(closed_from, PILL_CLOSE_MS as u64)), 0.0);
    }

    #[test]
    fn leaving_mid_open_turns_back_from_where_the_pill_is_without_a_jump() {
        let start = Instant::now();
        let mut motion = PillMotion::default();
        motion.aim(true, start);
        let turn = at(start, 60);
        let reached = motion.openness(turn);
        assert!(reached > 0.0 && reached < 1.0);
        motion.aim(false, turn);
        assert!((motion.openness(turn) - reached).abs() < 1e-4);
        assert!(motion.moving(at(turn, 1)));
        let span = PILL_CLOSE_MS * reached;
        assert_eq!(motion.openness(at(turn, span.ceil() as u64)), 0.0);
        motion.aim(true, at(turn, 20));
        let back = motion.openness(at(turn, 20));
        assert!(
            back > 0.0 && back < reached,
            "re-entering picks up mid-close"
        );
        motion.aim(true, at(turn, 30));
        assert!(
            motion.moving(at(turn, 30)),
            "aiming the same way again keeps the run"
        );
    }

    #[test]
    fn reduce_motion_opens_and_closes_the_pill_in_place() {
        let start = Instant::now();
        crate::sidebar::motion_clock::note_still(true);
        let mut motion = PillMotion::default();
        motion.aim(true, start);
        assert_eq!(motion.openness(start), 1.0);
        assert!(!motion.moving(start));
        motion.aim(false, start);
        assert_eq!(motion.openness(start), 0.0);
        crate::sidebar::motion_clock::note_still(false);
    }

    #[test]
    fn each_tabs_pill_keeps_its_own_motion_and_closed_tabs_are_pruned() {
        let owner = "sidebar-player:pill-test:p";
        let (a, b) = (TabId::new("a"), TabId::new("b"));
        let start = Instant::now();
        hover_pill(owner, &a, true, start);
        assert!(pill_motion(owner, &a).hovered());
        assert_eq!(pill_openness(owner, &b, start), 0.0, "b never opens with a");
        let moved = at(start, 80);
        hover_pill(owner, &a, false, moved);
        hover_pill(owner, &b, true, moved);
        let a_left = pill_openness(owner, &a, at(moved, 40));
        let b_open = pill_openness(owner, &b, at(moved, 40));
        assert!(a_left > 0.0 && a_left < 1.0, "a closes from where it was");
        assert!(b_open > 0.0 && b_open < 1.0, "b opens on its own clock");
        assert_eq!(kept_pills(owner), 2);
        prune_pills(owner, |tab| *tab == b);
        assert_eq!(kept_pills(owner), 1, "a closed tab drops its pill");
        assert_eq!(pill_motion(owner, &a), PillMotion::default());
        assert_eq!(pill_key(owner, &b), format!("{owner}:volume:b"));
        prune_pills(owner, |_| false);
        assert_eq!(kept_pills(owner), 0);
    }

    #[test]
    fn pill_state_belongs_to_its_window() {
        let owner = "mini:pill-window:t";
        hover_pill(owner, &TabId::new("t"), true, Instant::now());
        assert!(owned(&pill_key(owner, &TabId::new("t")), "pill-window"));
        assert!(!owned(&pill_key(owner, &TabId::new("t")), "pill-win"));
        prune_pills(owner, |_| false);
    }

    #[test]
    fn a_press_reads_the_level_under_the_pointer_in_whole_percents() {
        let bounds = Bounds::new(
            gpui::point(gpui::px(10.0), gpui::px(0.0)),
            gpui::size(gpui::px(200.0), gpui::px(20.0)),
        );
        assert_eq!(level_at(bounds, gpui::px(0.0)), 0.0);
        assert_eq!(level_at(bounds, gpui::px(10.0)), 0.0);
        assert_eq!(level_at(bounds, gpui::px(110.0)), 0.5);
        assert_eq!(level_at(bounds, gpui::px(161.3)), 0.76);
        assert_eq!(level_at(bounds, gpui::px(400.0)), 1.0);
    }
}
