use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::scale::px;
use ardia_state::TabId;
use ardia_state::model::SidebarSide;
use ardia_state::tabs::Tab;
use ardia_theme::motion::{CubicBezier, HOVER_CARD_DELAY_MS, HOVER_CARD_FADE_MS};
use gpui::{
    AnchoredPositionMode, AnyElement, App, Bounds, IntoElement, MouseButton, ParentElement, Pixels,
    Point, RenderOnce, SharedString, Styled, Window, anchored, canvas, deferred, div, point,
    prelude::*,
};

use crate::msg::{Emit, Msg};
use crate::primitives::glass_states::{
    GLASS_CONTROL_GROUP, GlassBacking, GlassStates, stateful_glass,
};
use crate::primitives::icons::{Icon, icon};
use crate::sidebar::pinned_grid::TileInk;
use crate::sidebar::row_look;
use crate::window::backdrop_fallback::PanelFallback;
use crate::window::chrome::Chrome;

pub const WIDTH: f32 = 264.0;
pub const GAP: f32 = ardia_theme::tokens::space::M;
pub const PAD: f32 = ardia_theme::tokens::space::ML;
pub const HEADER: f32 = 18.0;
pub const WINDOW_MARGIN: f32 = ardia_theme::tokens::space::M;
pub const LEAVE_TOWARD_MS: u64 = ardia_theme::motion::HOVER_CARD_LEAVE_TOWARD_MS;
pub const ACTION_HEIGHT: f32 = 44.0;
pub const ACTION_GAP: f32 = ardia_theme::tokens::space::XS;
pub const PANEL_RADIUS: f32 = ardia_theme::tokens::radius::CARD;
pub const CAPTION_RISE: f32 = 1.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub tab: TabId,
    pub anchor: Bounds<Pixels>,
    pub generation: u64,
    calendar_preview: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Fade {
    from: f32,
    to: f32,
    started: Instant,
    pub(crate) span: Duration,
}

impl Fade {
    pub(crate) fn alpha(&self, now: Instant, still: bool) -> f32 {
        if still || self.span.is_zero() {
            return self.to;
        }
        let t = (now.saturating_duration_since(self.started).as_secs_f32()
            / self.span.as_secs_f32())
        .clamp(0.0, 1.0);
        let eased = CubicBezier::HOVER_CARD.ease(f64::from(t)) as f32;
        self.from + (self.to - self.from) * eased
    }

    pub(crate) fn running(&self, now: Instant, still: bool) -> bool {
        !still && !self.span.is_zero() && now.saturating_duration_since(self.started) < self.span
    }

    pub(crate) fn retarget(from: f32, to: f32, now: Instant, still: bool) -> Self {
        Self::over(from, to, now, still, HOVER_CARD_FADE_MS)
    }

    pub(crate) fn over(from: f32, to: f32, now: Instant, still: bool, full_ms: u64) -> Self {
        let distance = (to - from).abs();
        let ms = if still || distance < 1e-4 {
            0
        } else {
            ((full_ms as f32) * distance).round().max(1.0) as u64
        };
        Self {
            from,
            to,
            started: now,
            span: Duration::from_millis(ms),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct CardState {
    pub generation: u64,
    pub leave_generation: u64,
    pub pending: Option<TabId>,
    pub pointer_moved: bool,
    pub shown: Option<Shown>,
    pub leaving: Option<Shown>,
    fade: Option<Fade>,
    pub card_hovered: bool,
    pub anchors: HashMap<TabId, Bounds<Pixels>>,
    pub card: Option<Bounds<Pixels>>,
    pub exit: Option<Point<Pixels>>,
    pub aim_generation: u64,
    pub aiming: bool,
    pub aim_row: Option<TabId>,
}

pub type LeaveHook = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

crate::window::forget::window_state! {
    static CARDS: HashMap<String, CardState>;
    static LEAVE_HOOKS: HashMap<String, (TabId, LeaveHook)>;
    static PENDING_LEAVES: HashMap<String, LeaveHook>;
    static PAINTED_BACKDROPS: HashMap<String, PanelFallback>;
}

pub fn note_painted_backdrop(window: &str, painted: Option<PanelFallback>) {
    PAINTED_BACKDROPS.with(|backdrops| {
        let mut backdrops = backdrops.borrow_mut();
        match painted {
            Some(painted) => {
                backdrops.insert(window.to_owned(), painted);
            }
            None => {
                backdrops.remove(window);
            }
        }
    });
}

pub(crate) fn painted_backdrop(window: &str) -> Option<PanelFallback> {
    PAINTED_BACKDROPS.with(|backdrops| backdrops.borrow().get(window).cloned())
}

pub(crate) fn holds_card(window: &str, key: &TabId) -> bool {
    CARDS.with(|cards| {
        cards.borrow().get(window).is_some_and(|s| {
            s.pending.as_ref() == Some(key)
                || s.shown.as_ref().is_some_and(|shown| &shown.tab == key)
                || s.leaving
                    .as_ref()
                    .is_some_and(|leaving| &leaving.tab == key)
        })
    })
}

pub(crate) fn presents(window: &str, key: &TabId) -> bool {
    CARDS.with(|cards| {
        cards.borrow().get(window).is_some_and(|s| {
            s.shown.as_ref().is_some_and(|shown| &shown.tab == key)
                || s.leaving
                    .as_ref()
                    .is_some_and(|leaving| &leaving.tab == key)
        })
    })
}

pub(crate) fn has_overlay(window: &str) -> bool {
    CARDS.with(|cards| {
        cards
            .borrow()
            .get(window)
            .is_some_and(|s| s.shown.is_some() || s.leaving.is_some())
    })
}

fn with_state<R>(window: &str, f: impl FnOnce(&mut CardState) -> R) -> R {
    CARDS.with(|cards| f(cards.borrow_mut().entry(window.to_owned()).or_default()))
}

pub fn pointer_on_card(window: &str, pointer: Point<Pixels>) -> bool {
    with_state(window, |s| s.shown.is_some() && pointer_in_card(s, pointer))
}

pub fn shown_tab(window: &str) -> Option<TabId> {
    with_state(window, |s| s.shown.as_ref().map(|shown| shown.tab.clone()))
}

fn current_alpha(state: &CardState, now: Instant, still: bool) -> f32 {
    state
        .fade
        .map_or(if state.shown.is_some() { 1.0 } else { 0.0 }, |fade| {
            fade.alpha(now, still)
        })
}

pub fn blocked(window_key: &str) -> bool {
    crate::window::hover_hold::hover_held(window_key)
        || crate::window::hover_hold::sidebar_sliding(window_key)
        || crate::sidebar::pager::active(window_key)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub side: SidebarSide,
    pub window_width: f32,
    pub sidebar_edge: f32,
}

pub fn card_origin(anchor: Bounds<Pixels>, frame: Frame, scale: f32) -> (f32, f32) {
    card_origin_sized(anchor, frame, scale, WIDTH)
}

pub fn card_origin_sized(
    anchor: Bounds<Pixels>,
    frame: Frame,
    scale: f32,
    width: f32,
) -> (f32, f32) {
    let left = f32::from(anchor.origin.x);
    let right = f32::from(anchor.right());
    let center = f32::from(anchor.center().y);
    let gap = GAP * scale;
    let top = (center - (PAD + HEADER / 2.0) * scale)
        .round()
        .max(WINDOW_MARGIN * scale);
    match frame.side {
        SidebarSide::Right => {
            let edge = left.min(frame.sidebar_edge);
            (edge - gap - width * scale, top)
        }
        SidebarSide::Left => (right.max(frame.sidebar_edge) + gap, top),
    }
}

pub(crate) fn refresh_after(
    window: &mut Window,
    cx: &mut App,
    wait: Duration,
    then: impl FnOnce(&App) -> bool + 'static,
) {
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(wait).await;
            let _ = cx.update(|window, cx| {
                if then(cx) {
                    window.refresh();
                }
            });
        })
        .detach();
}

fn interrupt_state(window_key: &str) -> (bool, Option<LeaveHook>) {
    crate::media::volume::release_under(&mini_owner(window_key));
    let had = with_state(window_key, |s| {
        let had = s.pending.is_some() || s.shown.is_some() || s.leaving.is_some();
        s.pending = None;
        s.pointer_moved = false;
        s.shown = None;
        s.leaving = None;
        s.fade = None;
        s.card_hovered = false;
        s.card = None;
        s.exit = None;
        s.aiming = false;
        s.aim_row = None;
        s.generation += 1;
        s.leave_generation += 1;
        s.aim_generation += 1;
        had
    });
    let hook = LEAVE_HOOKS
        .with(|hooks| hooks.borrow_mut().remove(window_key))
        .map(|(_, hook)| hook);
    (had, hook)
}

pub(crate) fn interrupt_deferred(window_key: &str) -> bool {
    let (had, hook) = interrupt_state(window_key);
    if let Some(hook) = hook {
        PENDING_LEAVES.with(|hooks| hooks.borrow_mut().insert(window_key.to_owned(), hook));
    }
    had
}

#[cfg(test)]
pub(crate) fn set_leave_hook(window_key: &str, tab: TabId, hook: LeaveHook) {
    LEAVE_HOOKS.with(|hooks| {
        hooks
            .borrow_mut()
            .insert(window_key.to_owned(), (tab, hook))
    });
}

pub fn has_pending_leave(window_key: &str) -> bool {
    PENDING_LEAVES.with(|hooks| hooks.borrow().contains_key(window_key))
}

pub fn run_pending_leave(window_key: &str, window: &mut Window, cx: &mut App) {
    let hook = PENDING_LEAVES.with(|hooks| hooks.borrow_mut().remove(window_key));
    if let Some(hook) = hook {
        hook(window, cx);
    }
}

pub fn interrupt_now(window_key: &str, window: &mut Window, cx: &mut App) -> bool {
    run_pending_leave(window_key, window, cx);
    let (had, hook) = interrupt_state(window_key);
    if let Some(hook) = hook {
        hook(window, cx);
    }
    had
}

pub fn interrupt(window_key: &str, window: &mut Window, cx: &mut App) {
    if interrupt_now(window_key, window, cx) {
        window.refresh();
    }
}

pub fn dismiss(window_key: &str, window: &mut Window, cx: &mut App) {
    crate::media::volume::release_under(&mini_owner(window_key));
    let key = window_key.to_owned();
    let now = crate::sidebar::motion_clock::now_in(cx);
    let still = crate::sidebar::motion_clock::still();
    let leaving = with_state(window_key, |s| {
        s.pending = None;
        s.card_hovered = false;
        s.generation += 1;
        s.aim_generation += 1;
        s.aiming = false;
        s.aim_row = None;
        let shown = s.shown.take()?;
        let tab = shown.tab.clone();
        let alpha = current_alpha(s, now, still);
        let next = Fade::retarget(alpha, 0.0, now, still);
        let wait = next.span;
        s.leave_generation += 1;
        if wait.is_zero() {
            s.leaving = None;
            s.fade = None;
        } else {
            s.leaving = Some(shown);
            s.fade = Some(next);
        }
        Some((s.leave_generation, tab, wait))
    });
    let Some((leave, leaving_tab, wait)) = leaving else {
        return;
    };
    let hook = LEAVE_HOOKS
        .with(|hooks| hooks.borrow_mut().remove(window_key))
        .filter(|(tab, _)| tab == &leaving_tab)
        .map(|(_, hook)| hook);
    if let Some(hook) = hook {
        hook(window, cx);
    }
    window.refresh();
    if wait.is_zero() {
        return;
    }
    refresh_after(window, cx, wait, move |_| {
        with_state(&key, |s| {
            if s.leave_generation == leave {
                s.leaving = None;
                if s.shown.is_none() {
                    s.fade = None;
                }
                true
            } else {
                false
            }
        })
    });
}

pub fn clear_tab(window_key: &str, key: &TabId, window: &mut Window, cx: &mut App) {
    let held = with_state(window_key, |s| {
        let pending = s.pending.as_ref() == Some(key);
        let shown = s.shown.as_ref().is_some_and(|shown| &shown.tab == key);
        let leaving = s
            .leaving
            .as_ref()
            .is_some_and(|leaving| &leaving.tab == key);
        if pending {
            s.pending = None;
            s.generation += 1;
        }
        if shown {
            s.shown = None;
            s.card_hovered = false;
            s.card = None;
            s.exit = None;
            s.aim_generation += 1;
            s.aiming = false;
            s.aim_row = None;
        }
        if leaving {
            s.leaving = None;
            s.leave_generation += 1;
        }
        if s.shown.is_none() && s.leaving.is_none() {
            s.fade = None;
        }
        s.anchors.remove(key);
        pending || shown || leaving
    });
    let hook = LEAVE_HOOKS.with(|hooks| {
        let mut hooks = hooks.borrow_mut();
        match hooks.get(window_key) {
            Some((tab, _)) if tab == key => hooks.remove(window_key).map(|(_, hook)| hook),
            _ => None,
        }
    });
    if let Some(hook) = hook {
        hook(window, cx);
    }
    if held {
        window.refresh();
    }
}

pub fn note_skipped_hover_player(window_key: &str, host: &dyn crate::UiHost, tab: &TabId) {
    if blocked(window_key) || !host.hover_player_waits_for_playback(tab) {
        return;
    }
    ardia_telemetry::counts::count("tab_hover_players_skipped_before_playback");
}

fn row_hovered(
    window_key: &str,
    tab: &TabId,
    hovered: bool,
    side: SidebarSide,
    calendar_preview: bool,
    window: &mut Window,
    cx: &mut App,
) {
    if mini_held(window_key) {
        return;
    }
    if hovered {
        if blocked(window_key) {
            return;
        }
        let now = crate::sidebar::motion_clock::now_in(cx);
        let still = crate::sidebar::motion_clock::still();
        let resumed = with_state(window_key, |s| {
            let same_leaving = s
                .leaving
                .as_ref()
                .is_some_and(|leaving| &leaving.tab == tab);
            if !same_leaving || s.shown.is_some() {
                return false;
            }
            let Some(leaving) = s.leaving.take() else {
                return false;
            };
            let alpha = current_alpha(s, now, still);
            s.pending = None;
            s.exit = None;
            s.aiming = false;
            s.aim_row = None;
            s.generation += 1;
            s.leave_generation += 1;
            s.fade = Some(Fade::retarget(alpha, 1.0, now, still));
            s.shown = Some(Shown {
                tab: leaving.tab,
                anchor: s.anchors.get(tab).copied().unwrap_or(leaving.anchor),
                generation: s.generation,
                calendar_preview,
            });
            true
        });
        if resumed {
            if !crate::sidebar::group_list::is_group_panel_key(tab) {
                crate::press_telemetry::note_hover_card_shown();
            }
            window.refresh();
            return;
        }
        let mouse = window.mouse_position();
        let hold = with_state(window_key, |s| {
            let shown = s.shown.as_ref().filter(|shown| &shown.tab != tab)?;
            if calendar_crossing(shown, mouse, side) {
                return Some(CALENDAR_CROSSING_MS);
            }
            let from = s.exit.unwrap_or(mouse);
            s.card
                .is_some_and(|card| card_reach(card, from, mouse) != CardReach::Away)
                .then_some(AIM_HOLD_MS)
        });
        if let Some(hold) = hold {
            hold_for_aim(window_key, tab, side, calendar_preview, hold, window, cx);
            return;
        }
        let showing_other = with_state(window_key, |s| {
            s.aim_generation += 1;
            s.aiming = false;
            s.aim_row = None;
            s.shown.as_ref().is_some_and(|shown| &shown.tab != tab)
        });
        if showing_other {
            dismiss(window_key, window, cx);
        }
        let generation = with_state(window_key, |s| {
            s.generation += 1;
            s.pending = Some(tab.clone());
            s.pointer_moved = crate::sidebar::scroll_hold::replaying();
            s.generation
        });
        let key = window_key.to_owned();
        let target = tab.clone();
        refresh_after(
            window,
            cx,
            Duration::from_millis(HOVER_CARD_DELAY_MS),
            move |cx| {
                let held = blocked(&key);
                let now = crate::sidebar::motion_clock::now_in(cx);
                let still = crate::sidebar::motion_clock::still();
                with_state(&key, |s| {
                    if held
                        || s.generation != generation
                        || s.pending.as_ref() != Some(&target)
                        || !s.pointer_moved
                    {
                        return false;
                    }
                    let Some(anchor) = s.anchors.get(&target).copied() else {
                        return false;
                    };
                    let start = if s.leaving.as_ref().is_some_and(|l| l.tab == target) {
                        current_alpha(s, now, still)
                    } else {
                        0.0
                    };
                    s.pending = None;
                    s.leaving = None;
                    s.exit = None;
                    s.card = None;
                    s.aiming = false;
                    s.fade = Some(Fade::retarget(start, 1.0, now, still));
                    s.shown = Some(Shown {
                        tab: target.clone(),
                        anchor,
                        generation,
                        calendar_preview,
                    });
                    if !crate::sidebar::group_list::is_group_panel_key(&target) {
                        crate::press_telemetry::note_hover_card_shown();
                    }
                    true
                })
            },
        );
        return;
    }
    let shown = with_state(window_key, |s| {
        if s.aim_row.as_ref() == Some(tab) {
            s.aim_row = None;
        }
        if s.pending.as_ref() == Some(tab) {
            s.pending = None;
            s.generation += 1;
        }
        s.shown.clone().filter(|shown| &shown.tab == tab)
    });
    let Some(shown) = shown else {
        return;
    };
    let mouse = window.mouse_position();
    let card = with_state(window_key, |s| {
        s.exit = Some(mouse);
        s.card
    });
    let crossing = calendar_crossing(&shown, mouse, side);
    if !crossing && left_away_from_card(shown.anchor, card, mouse, side) {
        dismiss(window_key, window, cx);
        return;
    }
    let key = window_key.to_owned();
    let generation = shown.generation;
    let wait = Duration::from_millis(if crossing {
        CALENDAR_CROSSING_MS
    } else {
        LEAVE_TOWARD_MS
    });
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(wait).await;
            let _ = cx.update(|window, cx| {
                let stale = with_state(&key, |s| {
                    !pointer_in_card(s, window.mouse_position())
                        && !s.aiming
                        && s.shown.as_ref().is_some_and(|x| x.generation == generation)
                }) && !mini_held(&key);
                if stale {
                    dismiss(&key, window, cx);
                }
            });
        })
        .detach();
}

pub const AIM_HOLD_MS: u64 = 200;
const CALENDAR_CROSSING_MS: u64 = 300;
const EXIT_SLOP: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardReach {
    Covered,
    Aiming,
    Away,
}

fn side_of(a: Point<Pixels>, b: Point<Pixels>, p: Point<Pixels>) -> f32 {
    f32::from(b.x - a.x) * f32::from(p.y - a.y) - f32::from(b.y - a.y) * f32::from(p.x - a.x)
}

pub fn card_reach(card: Bounds<Pixels>, from: Point<Pixels>, p: Point<Pixels>) -> CardReach {
    if card.contains(&p) {
        return CardReach::Covered;
    }
    if card.contains(&from) {
        return CardReach::Away;
    }
    let rightward = from.x <= card.origin.x;
    let near = if rightward {
        card.origin.x
    } else {
        card.right()
    };
    if (rightward && p.x < from.x) || (!rightward && p.x > from.x) {
        return CardReach::Away;
    }
    let top = gpui::point(near, card.origin.y);
    let bottom = gpui::point(near, card.bottom());
    let a = side_of(from, top, p);
    let b = side_of(top, bottom, p);
    let c = side_of(bottom, from, p);
    if (a < 0.0 || b < 0.0 || c < 0.0) && (a > 0.0 || b > 0.0 || c > 0.0) {
        CardReach::Away
    } else {
        CardReach::Aiming
    }
}

pub fn left_away_from_card(
    anchor: Bounds<Pixels>,
    card: Option<Bounds<Pixels>>,
    exit: Point<Pixels>,
    side: SidebarSide,
) -> bool {
    let card_on_right = card.map_or(side == SidebarSide::Left, |card| {
        card.origin.x >= anchor.right()
    });
    let slop = crate::scale::px(EXIT_SLOP);
    let behind = if card_on_right {
        exit.x <= anchor.origin.x + slop
    } else {
        exit.x >= anchor.right() - slop
    };
    behind || exit.y <= anchor.origin.y + slop
}

fn calendar_crossing(shown: &Shown, pointer: Point<Pixels>, side: SidebarSide) -> bool {
    shown.calendar_preview
        && pointer.y >= shown.anchor.origin.y
        && pointer.y <= shown.anchor.bottom() + px(GAP)
        && match side {
            SidebarSide::Left => pointer.x >= shown.anchor.center().x,
            SidebarSide::Right => pointer.x <= shown.anchor.center().x,
        }
}

fn pointer_in_card(state: &CardState, pointer: Point<Pixels>) -> bool {
    state.card_hovered || state.card.is_some_and(|card| card.contains(&pointer))
}

fn hold_for_aim(
    window_key: &str,
    tab: &TabId,
    side: SidebarSide,
    calendar_preview: bool,
    hold: u64,
    window: &mut Window,
    cx: &mut App,
) {
    let aim = with_state(window_key, |s| {
        s.aim_generation += 1;
        s.aiming = true;
        s.aim_row = Some(tab.clone());
        s.aim_generation
    });
    ardia_telemetry::counts::count("hover_card_aim_holds");
    let key = window_key.to_owned();
    let tab = tab.clone();
    window
        .spawn(cx, async move |cx| {
            cx.background_executor()
                .timer(Duration::from_millis(hold))
                .await;
            let _ = cx.update(|window, cx| {
                let (current, on_card) = with_state(&key, |s| {
                    let current = s.aim_generation == aim;
                    if current {
                        s.aiming = false;
                    }
                    (current, pointer_in_card(s, window.mouse_position()))
                });
                if !current || on_card || mini_held(&key) {
                    return;
                }
                ardia_telemetry::counts::count("hover_card_aim_holds_ended");
                let still_on_row = with_state(&key, |s| s.aim_row.take().as_ref() == Some(&tab));
                dismiss(&key, window, cx);
                if still_on_row {
                    row_hovered(&key, &tab, true, side, calendar_preview, window, cx);
                    with_state(&key, |s| s.pointer_moved = true);
                }
            });
        })
        .detach();
}

fn mini_owner(window_key: &str) -> String {
    format!("mini:{window_key}")
}

fn mini_held(window_key: &str) -> bool {
    with_state(window_key, |s| s.shown.is_some())
        && crate::media::volume::held_under(&mini_owner(window_key))
}

fn card_hover(key: String, generation: u64) -> impl Fn(&bool, &mut Window, &mut App) {
    move |hovered, window, cx| {
        let left = with_state(&key, |s| {
            if s.shown
                .as_ref()
                .is_none_or(|shown| shown.generation != generation)
            {
                return false;
            }
            let was_hovered = std::mem::replace(&mut s.card_hovered, *hovered);
            was_hovered && !*hovered
        }) && !mini_held(&key);
        if left {
            dismiss(&key, window, cx);
        }
    }
}

fn card_container(
    id: (&'static str, usize),
    selector: &'static str,
    key: &str,
    generation: u64,
    independent: bool,
) -> gpui::Stateful<gpui::Div> {
    let down_key = key.to_owned();
    div()
        .id(id)
        .debug_selector(move || selector.into())
        .occlude()
        .child(crate::content::web_slot::page_hole(PANEL_RADIUS))
        .on_hover(card_hover(key.to_owned(), generation))
        .when(independent, |this| {
            this.hover_listener_mode(gpui::HoverListenerMode::InputModalityIndependent)
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down_out(move |_, window, cx| {
            let active = with_state(&down_key, |s| {
                s.shown
                    .as_ref()
                    .is_some_and(|shown| shown.generation == generation)
            }) && !mini_held(&down_key);
            if active {
                dismiss(&down_key, window, cx);
            }
        })
        .child(card_probe(key))
}

fn active_card(window: &str, key: &TabId) -> Option<Shown> {
    with_state(window, |s| {
        s.shown
            .clone()
            .filter(|x| &x.tab == key)
            .or_else(|| s.leaving.clone().filter(|x| &x.tab == key))
    })
}

fn present_card(key: &str, x: f32, y: f32, panel: gpui::Stateful<gpui::Div>) -> AnyElement {
    let animated = FadingCard {
        window_key: key.to_owned(),
        panel,
    }
    .into_any_element();
    deferred(
        anchored()
            .position_mode(AnchoredPositionMode::Window)
            .position(point(gpui::px(x), gpui::px(y)))
            .snap_to_window_with_margin(px(WINDOW_MARGIN))
            .child(animated),
    )
    .with_priority(2)
    .into_any_element()
}

pub fn card_probe(window_key: &str) -> AnyElement {
    let key = window_key.to_owned();
    bounds_probe(move |bounds| with_state(&key, |s| s.card.replace(bounds)))
}

pub fn bounds_probe(
    record: impl Fn(Bounds<Pixels>) -> Option<Bounds<Pixels>> + 'static,
) -> AnyElement {
    canvas(
        move |bounds, window, _| {
            if record(bounds) != Some(bounds) {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

pub fn sidebar_surface(
    panel: gpui::Stateful<gpui::Div>,
    c: &Chrome,
    frame: crate::window::layout::Rect,
    body: impl IntoElement,
) -> gpui::Stateful<gpui::Div> {
    crate::sidebar::peek_backdrop::hover_card_surface(
        panel,
        c.look,
        [c.layout.width, c.layout.height],
        frame,
        painted_backdrop(c.window.id.as_str()),
        body,
    )
}

fn note_anchor(key: &str, tab: &TabId, bounds: Bounds<Pixels>) {
    with_state(key, |s| {
        if s.pending.as_ref() == Some(tab)
            || s.shown.as_ref().is_some_and(|shown| &shown.tab == tab)
        {
            s.anchors.insert(tab.clone(), bounds);
        } else {
            s.anchors.remove(tab);
        }
    });
}

struct ShowOnLaunch;

impl gpui::Global for ShowOnLaunch {}

pub fn show_on_launch(cx: &mut App) {
    cx.set_global(ShowOnLaunch);
}

fn show_at_rest(key: &str, tab: &TabId, anchor: Bounds<Pixels>) {
    with_state(key, |s| {
        s.generation += 1;
        s.fade = None;
        s.anchors.insert(tab.clone(), anchor);
        s.shown = Some(Shown {
            tab: tab.clone(),
            anchor,
            generation: s.generation,
            calendar_preview: false,
        });
    });
}

pub fn anchor_probe(window_key: &str, tab: &TabId) -> AnyElement {
    let key = window_key.to_owned();
    let tab = tab.clone();
    canvas(
        move |bounds, window, cx| {
            if cx.has_global::<ShowOnLaunch>() {
                cx.remove_global::<ShowOnLaunch>();
                show_at_rest(&key, &tab, bounds);
                window.refresh();
            }
            note_anchor(&key, &tab, bounds);
            crate::window::parts::on_reuse(|| {
                let key = key.clone();
                let tab = tab.clone();
                std::rc::Rc::new(move |_, _| note_anchor(&key, &tab, bounds))
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

pub fn frame_of(c: &Chrome) -> Frame {
    let side = c.state.settings.sidebar_side;
    let scale = crate::scale::current();
    let window_width = c.layout.width * scale;
    let sidebar_edge = match (c.layout.shown_sidebar(), side) {
        (Some(rect), SidebarSide::Right) => rect.x * scale,
        (Some(rect), SidebarSide::Left) => (rect.x + rect.w) * scale,
        (None, SidebarSide::Right) => window_width - c.layout.sidebar_width * scale,
        (None, SidebarSide::Left) => c.layout.sidebar_width * scale,
    };
    Frame {
        side,
        window_width,
        sidebar_edge,
    }
}

pub fn attach(
    row: gpui::Stateful<gpui::Div>,
    c: &Chrome,
    tab: &Arc<Tab>,
) -> gpui::Stateful<gpui::Div> {
    let key = c.window.id.as_str().to_owned();
    let id = tab.id.clone();
    let redraw = crate::window::panes::redraw_part();
    let host = Arc::clone(c.host);
    if !c.state.settings.show_tab_hover_menu {
        let row_key = id.as_str().to_owned();
        return row
            .on_hover(crate::sidebar::scroll_hold::held_hover(
                key.clone(),
                row_key,
                move |hovered, window, cx| {
                    if *hovered {
                        note_skipped_hover_player(&key, host.as_ref(), &id);
                    }
                    row_look::set_hovered(&key, id.as_str(), *hovered, redraw, window, cx)
                },
            ))
            .tooltip(crate::primitives::controls::tooltip(
                row_look::plain_tooltip(tab).into(),
                c.p,
            ));
    }
    let side = c.state.settings.sidebar_side;
    let calendar_preview = crate::live::views::calendar_tab(tab)
        && c.host.live().is_some_and(|live| live.calendar.show_preview);
    let card = card_for(c, tab);
    row.on_hover(crate::sidebar::scroll_hold::held_hover(
        key.clone(),
        id.as_str().to_owned(),
        move |hovered, window, cx| {
            if *hovered {
                note_skipped_hover_player(&key, host.as_ref(), &id);
            }
            row_look::set_hovered(&key, id.as_str(), *hovered, redraw, window, cx);
            row_hovered(&key, &id, *hovered, side, calendar_preview, window, cx)
        },
    ))
    .on_mouse_move({
        let key = c.window.id.as_str().to_owned();
        let id = tab.id.clone();
        move |_, _, _| {
            with_state(&key, |s| {
                if s.pending.as_ref() == Some(&id) {
                    s.pointer_moved = true;
                }
            })
        }
    })
    .child(anchor_probe(c.window.id.as_str(), &tab.id))
    .children(card)
}

#[derive(IntoElement)]
struct FadingCard {
    window_key: String,
    panel: gpui::Stateful<gpui::Div>,
}

impl RenderOnce for FadingCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = crate::sidebar::motion_clock::now_in(cx);
        let still = crate::sidebar::motion_clock::still();
        let (alpha, running) = with_state(&self.window_key, |s| {
            let alpha = current_alpha(s, now, still);
            let running = s.fade.is_some_and(|fade| fade.running(now, still));
            (alpha, running)
        });
        if running {
            window.request_animation_frame();
        }
        self.panel
            .when(alpha < 1.0, |el| el.opacity_group().opacity(alpha))
    }
}

fn card_for(c: &Chrome, tab: &Arc<Tab>) -> Option<AnyElement> {
    let surface = c.surface();
    let key = c.window.id.as_str();
    let state = active_card(key, &tab.id)?;
    let frame = frame_of(c);
    let scale = crate::scale::current();
    let player = c.host.shows_mini_player(&tab.id);
    let width = if player {
        crate::media::mini_player::WIDTH
    } else {
        WIDTH
    };
    let (x, y) = card_origin_sized(state.anchor, frame, scale, width);
    let mini = player
        .then(|| crate::media::mini_player::hover_player(&surface, tab))
        .flatten();
    if mini.is_none() {
        crate::media::volume::release_under(&mini_owner(key));
    }
    let own_surface = mini.or_else(|| crate::live::views::calendar_card(&surface, tab));
    let panel = card_container(
        ("hover-card", state.generation as usize),
        "tab-hover-card",
        key,
        state.generation,
        false,
    );
    let panel = match own_surface {
        Some(body) => panel.child(body),
        None => {
            let measured = with_state(key, |s| s.card);
            let origin = [x / scale, y / scale];
            let frame = super::peek_backdrop::measured_panel(measured, origin, width);
            let body = crate::chrome_surfaces::hover(c, &tab.id, tab_card(c, tab));
            sidebar_surface(panel, c, frame, body)
        }
    };
    Some(present_card(key, x, y, panel))
}

pub fn attach_card(
    row: gpui::Stateful<gpui::Div>,
    c: &Chrome,
    key: &TabId,
    width: f32,
    also: impl Fn(&bool, &mut Window, &mut App) + 'static,
    body: impl FnOnce() -> AnyElement,
) -> gpui::Stateful<gpui::Div> {
    if !c.state.settings.show_tab_hover_menu {
        return row.on_hover(crate::sidebar::scroll_hold::held_hover(
            c.window.id.as_str().to_owned(),
            key.as_str().to_owned(),
            also,
        ));
    }
    attach_panel(row, c, key, width, also, None, body)
}

pub fn attach_panel(
    row: gpui::Stateful<gpui::Div>,
    c: &Chrome,
    key: &TabId,
    width: f32,
    also: impl Fn(&bool, &mut Window, &mut App) + 'static,
    on_leave: Option<LeaveHook>,
    body: impl FnOnce() -> AnyElement,
) -> gpui::Stateful<gpui::Div> {
    let window_key = c.window.id.as_str().to_owned();
    let side = c.state.settings.sidebar_side;
    let id = key.clone();
    let card = card_shell(c, key, width, body);
    let shown_here = with_state(&window_key, |s| {
        s.shown.as_ref().is_some_and(|shown| &shown.tab == key)
    });
    if let Some(hook) = on_leave.filter(|_| shown_here) {
        LEAVE_HOOKS.with(|hooks| {
            hooks
                .borrow_mut()
                .insert(window_key.clone(), (key.clone(), hook))
        });
    }
    row.on_hover(crate::sidebar::scroll_hold::held_hover(
        window_key.clone(),
        key.as_str().to_owned(),
        move |hovered, window, cx| {
            also(hovered, window, cx);
            row_hovered(&window_key, &id, *hovered, side, false, window, cx)
        },
    ))
    .hover_listener_mode(gpui::HoverListenerMode::InputModalityIndependent)
    .on_mouse_move({
        let window_key = c.window.id.as_str().to_owned();
        let id = key.clone();
        move |_, _, _| {
            with_state(&window_key, |s| {
                if s.pending.as_ref() == Some(&id) {
                    s.pointer_moved = true;
                }
            })
        }
    })
    .child(anchor_probe(c.window.id.as_str(), key))
    .children(card)
}

fn card_shell(
    c: &Chrome,
    key: &TabId,
    width: f32,
    body: impl FnOnce() -> AnyElement,
) -> Option<AnyElement> {
    let window_key = c.window.id.as_str();
    let state = active_card(window_key, key)?;
    let (x, y) = card_origin_sized(state.anchor, frame_of(c), crate::scale::current(), width);
    let panel = card_container(
        ("live-hover-card", state.generation as usize),
        "live-hover-card",
        window_key,
        state.generation,
        true,
    )
    .child(body());
    Some(present_card(window_key, x, y, panel))
}

pub fn card_address(url: &str, full_url: bool) -> String {
    if url.is_empty() {
        return String::new();
    }
    if full_url {
        return ardia_state::omnibox::url::display_url(url);
    }
    let host = ardia_state::omnibox::url::host_of(url);
    if host.is_empty() {
        ardia_state::omnibox::url::display_url(url)
    } else {
        ardia_state::omnibox::url::display_host(&host)
    }
}

pub fn away_from_pin(tab: &Tab) -> bool {
    crate::sidebar::away_title::away_from_pin(tab)
}

fn tile_fill(
    tile: gpui::Stateful<gpui::Div>,
    look: &crate::look::Look,
    glass: bool,
    ink: TileInk,
) -> gpui::Stateful<gpui::Div> {
    let radius = ardia_theme::layout::sidebar::PINNED_TILE_RADIUS;
    let tile = tile.relative().rounded(px(radius)).continuous_corners();
    if glass {
        return tile.group(GLASS_CONTROL_GROUP).child(stateful_glass(
            look,
            radius,
            GlassStates::TILE,
            GlassBacking::Native,
        ));
    }
    tile.bg(ink.rest)
        .when_some(ink.stroke, |tile, stroke| {
            tile.border(px(ardia_theme::layout::sidebar::PINNED_RESTING_HAIRLINE))
                .border_color(stroke)
        })
        .hover(move |style| style.bg(ink.hover))
        .active(move |style| style.bg(ink.pressed))
}

fn action_label_color(p: &crate::look::Palette, glass: bool) -> gpui::Hsla {
    if glass { p.text } else { p.text_secondary }
}

pub(crate) fn action_face(
    id: impl Into<gpui::ElementId>,
    look: &crate::look::Look,
    glass: bool,
    ink: TileInk,
    glyph: impl IntoElement,
    label: impl Into<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .h(px(ACTION_HEIGHT))
        .map(|this| tile_fill(this, look, glass, ink))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(ACTION_GAP))
        .cursor_pointer()
        .child(
            div()
                .w(px(18.))
                .h(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .child(glyph),
        )
        .child(
            div()
                .text_size(px(crate::primitives::tokens::type_size::tiny()))
                .line_height(px(crate::primitives::tokens::line_height::tiny()))
                .relative()
                .top(px(-CAPTION_RISE))
                .text_color(action_label_color(&look.p, glass))
                .whitespace_nowrap()
                .child(label.into()),
        )
}

pub(crate) fn action_row(actions: Vec<AnyElement>) -> gpui::Div {
    div()
        .w_full()
        .mt(px(row_look::SPACE_M))
        .flex()
        .gap(px(ACTION_GAP))
        .children(actions)
}

fn chrome_action_face(
    c: &Chrome,
    id: &'static str,
    glyph: Icon,
    color: gpui::Hsla,
    label: &'static str,
) -> gpui::Stateful<gpui::Div> {
    action_face(
        id,
        c.look,
        crate::sidebar::pinned_grid::tile_glass(c),
        crate::sidebar::pinned_grid::tile_ink(c),
        icon(glyph, 13., color),
        label,
    )
}

fn action_tile(
    c: &Chrome,
    key: &'static str,
    glyph: Icon,
    label: &'static str,
    active: bool,
    msgs: Vec<Msg>,
) -> AnyElement {
    let emit: Emit = c.emit.clone();
    let window_key = c.window.id.as_str().to_owned();
    let color = if active { c.p.accent } else { c.p.icon };
    chrome_action_face(c, key, glyph, color, label)
        .debug_selector(move || format!("hover-card-{key}"))
        .on_click(move |_, window, cx| {
            crate::press_telemetry::note_hover_card_press(key == "reset");
            for msg in &msgs {
                emit.send(msg.clone(), window, cx);
            }
            dismiss(&window_key, window, cx);
        })
        .into_any_element()
}

fn pip_tile(c: &Chrome, tab: &ardia_state::TabId, pip: bool) -> AnyElement {
    let host = Arc::clone(c.host);
    let id = tab.clone();
    let window_key = c.window.id.as_str().to_owned();
    chrome_action_face(
        c,
        "pip",
        Icon::PictureInPicture,
        c.p.icon,
        if pip { "Exit PiP" } else { "PiP" },
    )
    .on_click(move |_, window, cx| {
        crate::press_telemetry::note_hover_card_press(false);
        host.send(crate::HostCommand::ToggleMediaPip(id.clone()));
        dismiss(&window_key, window, cx);
    })
    .into_any_element()
}

fn bookmark_of(c: &Chrome, tab: &Tab) -> Option<ardia_state::ids::BookmarkId> {
    c.state
        .bookmarks_of(&tab.profile_id)
        .filter(|_| !tab.url.is_empty())
        .and_then(|tree| tree.find_url(&tab.url).map(|node| node.id().clone()))
}

fn actions(c: &Chrome, tab: &Tab) -> Vec<AnyElement> {
    let mut out = Vec::new();
    let pinned = tab.pin.is_some();
    out.push(action_tile(
        c,
        "pin",
        if pinned { Icon::PinSlash } else { Icon::Pin },
        if pinned { "Unpin" } else { "Pin" },
        false,
        vec![Msg::Store(ardia_state::Action::SetPin {
            tab: tab.id.clone(),
            pin: if pinned {
                None
            } else {
                Some(ardia_state::model::TabPin::TILE)
            },
        })],
    ));
    if !tab.url.is_empty() && c.state.settings.show_bookmarks {
        let existing = bookmark_of(c, tab);
        let msg = match existing.clone() {
            Some(id) => Msg::Store(ardia_state::Action::RemoveBookmark {
                profile: tab.profile_id.clone(),
                id,
            }),
            None => Msg::Store(ardia_state::Action::AddBookmark {
                profile: tab.profile_id.clone(),
                parent: None,
                title: tab.display_title(),
                url: tab.url.clone(),
            }),
        };
        out.push(action_tile(
            c,
            "bookmark",
            if existing.is_some() {
                Icon::BookmarkFill
            } else {
                Icon::Bookmark
            },
            "Bookmark",
            existing.is_some(),
            vec![msg],
        ));
    }
    if !c.is_active(&tab.id) && !pinned {
        out.push(action_tile(
            c,
            "split",
            Icon::Split,
            "Split",
            false,
            vec![
                Msg::Store(ardia_state::Action::ActivateTab {
                    tab: tab.id.clone(),
                }),
                Msg::command("openSplitPane"),
            ],
        ));
    }
    let pip = c.host.media_pip_open(&tab.id);
    let video = pip
        || c.host
            .media_session(&tab.id)
            .is_some_and(|session| session.now.has_video);
    if video {
        out.push(pip_tile(c, &tab.id, pip));
    }
    if away_from_pin(tab) {
        out.push(action_tile(
            c,
            "reset",
            Icon::Undo,
            "Reset",
            false,
            vec![Msg::Store(ardia_state::Action::ReturnToPinnedUrl {
                tab: tab.id.clone(),
            })],
        ));
    }
    out
}

pub fn tab_card(c: &Chrome, tab: &Tab) -> AnyElement {
    crate::window::chrome::TabHoverCard::new(
        tab,
        c.favicon(tab),
        c.look.icon_points(16.),
        c.state.settings.show_full_url_in_tab_hover_menu,
        c.p,
    )
    .body()
    .child(action_row(actions(c, tab)))
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    fn row(x: f32, y: f32) -> Bounds<Pixels> {
        Bounds::new(
            point(gpui::px(x), gpui::px(y)),
            size(gpui::px(209.), gpui::px(34.)),
        )
    }

    fn frame(side: SidebarSide, sidebar_edge: f32) -> Frame {
        Frame {
            side,
            window_width: 1200.,
            sidebar_edge,
        }
    }

    #[test]
    fn hover_card_glass_labels_contrast_with_sampled_plum_tiles() {
        use ardia_theme::{ProfileColor, RgbaColor, Theme, ThemeFamily};

        for (dark, tile) in [
            (false, RgbaColor::rgb8(240, 217, 221)),
            (true, RgbaColor::rgb8(83, 68, 71)),
        ] {
            let theme = Theme::preset(ThemeFamily::Preset(ProfileColor::Plum), dark);
            let p = crate::look::Palette::new(&theme, &theme.treatment(), theme.roles.text_primary);
            let ink = gpui::Rgba::from(action_label_color(&p, true));
            let label = RgbaColor::new(ink.r, ink.g, ink.b, ink.a).over(tile);
            assert!(label.contrast_ratio(tile) >= 4.5);
            assert_eq!(action_label_color(&p, false), p.text_secondary);
        }
    }

    #[test]
    fn hover_card_layout_metrics_and_addresses() {
        use crate::primitives::tokens::{line_height, type_size};
        assert_eq!((type_size::tiny(), line_height::tiny()), (10.0, 13.0));
        assert_eq!(
            (ACTION_HEIGHT - (16.0 + ACTION_GAP + line_height::tiny())) / 2.0,
            5.5
        );
        let left = frame(SidebarSide::Left, 221.);
        assert_eq!(
            card_origin(row(6., 200.), left, 1.),
            (229., 200. + 17. - 19.)
        );
        assert_eq!(card_origin(row(6., -30.), left, 1.).1, WINDOW_MARGIN);
        assert_eq!(
            card_origin(row(985., 100.), frame(SidebarSide::Right, 979.), 1.).0,
            979. - 8. - WIDTH
        );
        assert_eq!(card_address("", false), "");
        assert!(!card_address("https://github.com/a/b", false).contains('/'));
        assert!(card_address("https://github.com/a/b", true).contains("/a/b"));
    }
}
