use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use ardia_state::tabs::Tab;
use ardia_state::{ProfileId, TabId};
use ardia_theme::motion::CubicBezier;
use ardia_theme::tokens::{radius, space};
use gpui::{
    AnyElement, App, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, ObjectFit,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, div, img,
    prelude::*,
};

use crate::HostCommand;
use crate::icon_picker::symbols::{SymbolWeight, symbol};
use crate::media::marquee::marquee;
use crate::media::mini_player::{
    animating, artwork, end_seek, media_tokens, mute_title, muted, next_elapsed_tick_ms,
    next_remaining_tick_ms, now_ms, pip_control, seek_dragging, tabular_label, ticker, time_bar,
    toggle_mute,
};
use crate::media::session::{MediaAction, Session, format_time, transport_icons};
use crate::media::volume::{
    PillLook, VolumePill, pill_held, pill_openness, prune_pills, volume_dragging,
};
use crate::msg::Msg;
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::tooltip;
use crate::primitives::favicon::render_favicon;
use crate::scale::px;
use crate::window::chrome::Chrome;

mod keyboard;

use keyboard::{keyboard_switch, stack_opener, switch_to};

pub const ROW_HEIGHT: f32 = 40.0;
const ROW_INSET: f32 = space::S;
const TRAILING_INSET: f32 = space::XS;
const ART: f32 = 28.0;
const LIVE_DOT: f32 = 6.0;
const BUTTON: f32 = 24.0;

pub fn close_corner_inset() -> f32 {
    (radius::panel() - radius::control()).max(TRAILING_INSET)
}
const TITLE_HEIGHT: f32 = 16.0;
const ARTIST_HEIGHT: f32 = 14.0;
const TITLE_DROP: f32 = ARTIST_HEIGHT / 2.0;
const SEEK_ROW: f32 = 18.0;
const CONTROLS_ROW: f32 = 32.0;
const CONTROLS_GAP: f32 = space::S;
const CONTROLS_LIFT: f32 = space::S;
const TRANSPORT_BUTTONS_WIDTH: f32 = 4.0 * BUTTON + 26.0;
const TRAILING_FADE_END: f32 = 0.45;
const PIN_HANDOFF: f32 = 0.5;
const EXPANDED_BOTTOM: f32 = space::XS;
pub const EXPANDED_HEIGHT: f32 = ROW_HEIGHT + SEEK_ROW + CONTROLS_ROW + EXPANDED_BOTTOM;
pub const GROWTH: f32 = EXPANDED_HEIGHT - ROW_HEIGHT;
const HOVER_SLOP: f32 = space::M;
pub const EXPAND_MS: f32 = 220.0;
pub const COLLAPSE_MS: f32 = 180.0;
pub const COLLAPSE_DELAY_MS: f32 = 160.0;
pub const UNPIN_MS: f32 = 150.0;
const MARQUEE_PASSES_AT_REST: i32 = 1;
pub const SLOT_PAD: f32 = space::M;
pub const SIDEBAR_PLAYER_HEIGHT: f32 = ROW_HEIGHT + SLOT_PAD;
pub const CHIP: f32 = ROW_HEIGHT;
pub const CHIP_GAP: f32 = space::S;
pub const MAX_CHIPS: usize = 2;
pub const MIN_PILL: f32 = 120.0;
pub const STACK_ROW: f32 = 34.0;
pub const STACK_GAP: f32 = space::S;
pub const MAX_STACK: usize = 3;
const STACK_ART: f32 = 22.0;
const CHIP_DRIFT: f32 = space::M;
const BACK_HOLD: usize = MAX_STACK;
const PLAY_HOLD: usize = BACK_HOLD + 1;
const AHEAD_HOLD: usize = PLAY_HOLD + 1;
const PIP_HOLD: usize = AHEAD_HOLD + 1;
const CLOSE_HOLD: usize = PIP_HOLD + 1;
const PILL_HOLD: usize = CLOSE_HOLD + 1;
const OPENER_HOLD: usize = u16::BITS as usize - 1;
const VOLUME_HOLD: usize = OPENER_HOLD - 1;
pub const SWITCH_MS: f32 = 160.0;
const SWITCH_FROM: f32 = 0.4;

#[derive(Clone, Debug, Default)]
pub struct Motion {
    hovered: bool,
    trailing_hovered: bool,
    held_rows: u16,
    expanded: bool,
    slot_expanded: bool,
    collapse_from: Option<Instant>,
    from: f32,
    to: f32,
    started: Option<Instant>,
    span_ms: f32,
    pinned: bool,
    pin_from: f32,
    pin_to: f32,
    pin_started: Option<Instant>,
    pin_span_ms: f32,
    switched: Option<Instant>,
}

fn fade(t: f32) -> f32 {
    CubicBezier::HOVER_CARD.ease(f64::from(t.clamp(0.0, 1.0))) as f32
}

fn elapsed_ms(since: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(since).as_secs_f32() * 1000.0
}

impl Motion {
    pub fn progress(&self, now: Instant) -> f32 {
        let Some(started) = self.started else {
            return self.to;
        };
        let t = if self.span_ms <= 0.0 {
            1.0
        } else {
            elapsed_ms(started, now) / self.span_ms
        };
        self.from + (self.to - self.from) * fade(t)
    }

    fn settled(&self, now: Instant) -> bool {
        self.started
            .is_none_or(|s| self.span_ms <= 0.0 || elapsed_ms(s, now) >= self.span_ms)
    }

    fn run_to(&mut self, to: f32, span_ms: f32, now: Instant) {
        self.from = self.progress(now);
        self.to = to;
        self.started = Some(now);
        self.span_ms = if crate::sidebar::motion_clock::still() {
            0.0
        } else {
            span_ms
        };
    }

    pub fn step(&mut self, want: bool, now: Instant) {
        let was_expanded = self.expanded;
        if want {
            self.collapse_from = None;
            if !self.expanded {
                ardia_telemetry::counts::count("sidebar_player_expands");
                if self.to == 0.0 && !self.settled(now) {
                    ardia_telemetry::counts::count("sidebar_player_reopens");
                }
                self.expanded = true;
                self.run_to(1.0, EXPAND_MS, now);
            }
        } else if self.expanded {
            let since = *self.collapse_from.get_or_insert(now);
            if elapsed_ms(since, now) >= COLLAPSE_DELAY_MS {
                self.collapse_from = None;
                self.expanded = false;
                self.slot_expanded = false;
                self.run_to(0.0, COLLAPSE_MS, now);
            }
        }
        if crate::sidebar::motion_clock::still() {
            self.span_ms = 0.0;
        }
        let instant = self.span_ms <= 0.0;
        if !instant && self.expanded && self.settled(now) {
            self.slot_expanded = true;
        }
        let trailing_visible =
            !was_expanded || self.progress(now) < TRAILING_FADE_END || self.pin_moving(now);
        if self.trailing_hovered && !self.slot_expanded && !self.pinned && trailing_visible {
            let interrupting = self.pin_moving(now);
            let current = if interrupting { self.pin(now) } else { 1.0 };
            self.pinned = true;
            self.pin_from = current;
            self.pin_to = 1.0;
            self.pin_started = Some(now);
            self.pin_span_ms = if !interrupting || crate::sidebar::motion_clock::still() {
                0.0
            } else {
                UNPIN_MS * (1.0 - current).clamp(0.0, 1.0)
            };
        } else if !self.trailing_hovered && self.pinned {
            let current = self.pin(now);
            self.pinned = false;
            self.pin_from = current;
            self.pin_to = 0.0;
            self.pin_started = Some(now);
            self.pin_span_ms = if crate::sidebar::motion_clock::still() {
                0.0
            } else {
                UNPIN_MS * current.clamp(0.0, 1.0)
            };
        }
        if crate::sidebar::motion_clock::still() {
            self.pin_span_ms = 0.0;
        }
        if instant && self.expanded && self.settled(now) {
            self.slot_expanded = true;
        }
    }

    pub fn pin(&self, now: Instant) -> f32 {
        let Some(started) = self.pin_started else {
            return self.pin_to;
        };
        if self.pin_span_ms <= 0.0 {
            return self.pin_to;
        }
        let t = elapsed_ms(started, now) / self.pin_span_ms;
        if t >= 1.0 {
            return self.pin_to;
        }
        self.pin_from + (self.pin_to - self.pin_from) * fade(t)
    }

    fn pin_moving(&self, now: Instant) -> bool {
        self.pin_started
            .is_some_and(|at| self.pin_span_ms > 0.0 && elapsed_ms(at, now) < self.pin_span_ms)
    }

    pub fn moving(&self, now: Instant) -> bool {
        !self.settled(now)
            || self.collapse_from.is_some()
            || self.pin_moving(now)
            || self
                .switched
                .is_some_and(|at| elapsed_ms(at, now) < SWITCH_MS)
    }

    pub fn note_switch(&mut self, now: Instant) {
        self.switched = (!crate::sidebar::motion_clock::still()).then_some(now);
    }

    pub fn switch_fade(&self, now: Instant) -> f32 {
        self.switched.map_or(1.0, |at| {
            SWITCH_FROM + (1.0 - SWITCH_FROM) * fade(elapsed_ms(at, now) / SWITCH_MS)
        })
    }

    pub fn slot_expanded(&self) -> bool {
        self.slot_expanded
    }

    pub fn expanded(&self) -> bool {
        self.expanded
    }

    pub fn pinned(&self) -> bool {
        self.pinned
    }

    pub fn set_trailing_hovered(&mut self, hovered: bool) {
        self.trailing_hovered = hovered;
    }

    fn clear_pin(&mut self) {
        self.trailing_hovered = false;
        self.pinned = false;
        self.pin_from = 0.0;
        self.pin_to = 0.0;
        self.pin_started = None;
        self.pin_span_ms = 0.0;
    }

    pub fn hold_row(&mut self, index: usize, focused: bool) -> bool {
        let bit = u32::try_from(index)
            .ok()
            .and_then(|shift| 1u16.checked_shl(shift))
            .unwrap_or(0);
        let before = self.held_rows;
        if focused {
            self.held_rows |= bit;
        } else {
            self.held_rows &= !bit;
        }
        before != self.held_rows
    }

    pub fn keep_rows(&mut self, rows: usize, opener: bool) {
        for index in rows..MAX_STACK {
            self.hold_row(index, false);
        }
        if !opener {
            self.hold_row(OPENER_HOLD, false);
        }
    }

    pub fn keep_controls(&mut self, transport: bool, pip: bool) {
        if !transport {
            for index in [BACK_HOLD, PLAY_HOLD, AHEAD_HOLD] {
                self.hold_row(index, false);
            }
        }
        if !pip {
            self.hold_row(PIP_HOLD, false);
        }
    }

    pub fn row_focused(&self) -> bool {
        self.held_rows != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reveal {
    pub trailing: f32,
    pub unpinned: f32,
    pub title_drop: f32,
    pub artist: f32,
    pub seek: f32,
    pub controls: f32,
    pub controls_lift: f32,
    pub closing: f32,
}

fn ramp(p: f32, from: f32, to: f32) -> f32 {
    ((p - from) / (to - from)).clamp(0.0, 1.0)
}

pub fn reveal(p: f32, pin: f32) -> Reveal {
    Reveal {
        trailing: (1.0 - ramp(p, 0.0, TRAILING_FADE_END)).max(ramp(pin, PIN_HANDOFF, 1.0)),
        unpinned: 1.0 - ramp(pin, 0.0, PIN_HANDOFF),
        title_drop: TITLE_DROP * (1.0 - p),
        artist: ramp(p, 0.3, 1.0),
        seek: ramp(p, 0.7, 1.0),
        controls: ramp(p, TRAILING_FADE_END, 1.0),
        controls_lift: (-GROWTH + CONTROLS_LIFT) * (1.0 - p),
        closing: ramp(p, 0.5, 1.0),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SlotTop {
    points: f32,
    window: gpui::Pixels,
}

crate::window::forget::window_state! {
    static MOTIONS: HashMap<String, Motion> where |key: &String, window: &str| crate::window::forget::owns_after(key, "sidebar-player:", window);
    static PLAYER_SLOTS: HashMap<(String, ProfileId), SlotTop>;
    static SHOWN_PROFILE: HashMap<String, ProfileId>;
}

fn with_motion<R>(key: &str, f: impl FnOnce(&mut Motion) -> R) -> R {
    MOTIONS.with(|m| f(m.borrow_mut().entry(key.to_owned()).or_default()))
}

fn settle_motion(key: &str) {
    MOTIONS.with(|m| m.borrow_mut().remove(key));
}

pub fn motion_key(window: &str, profile: &ProfileId, shared: bool) -> String {
    if shared {
        format!("sidebar-player:{window}")
    } else {
        format!("sidebar-player:{window}:{profile}")
    }
}

fn interpolate(x: f32, from: &[f32], to: &[f32]) -> f32 {
    if x <= from[0] {
        return to[0];
    }
    for at in 1..from.len() {
        if x <= from[at] {
            let span = from[at] - from[at - 1];
            let t = if span > 0.0 {
                (x - from[at - 1]) / span
            } else {
                1.0
            };
            return to[at - 1] + (to[at] - to[at - 1]) * t;
        }
    }
    to[to.len() - 1]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stationary {
    pub visible: bool,
    pub dx: f32,
    pub dy: f32,
}

pub fn stationary_player(
    position: f32,
    slot: usize,
    width: f32,
    (before, after): (bool, bool),
    (shift_before, shift_after): (f32, f32),
) -> Stationary {
    let s = slot as f32;
    let across = [s - 1.0, s, s + 1.0];
    Stationary {
        visible: (!before || position >= s - 0.5) && (!after || position < s + 0.5),
        dx: interpolate(
            position,
            &across,
            &[
                if before { -width } else { 0.0 },
                0.0,
                if after { width } else { 0.0 },
            ],
        ),
        dy: interpolate(
            position,
            &across,
            &[
                if before { shift_before } else { 0.0 },
                0.0,
                if after { shift_after } else { 0.0 },
            ],
        ),
    }
}

pub fn shares_card(c: &Chrome) -> bool {
    let order = &c.state.profile_order;
    c.state.settings.playing_now_across_profiles
        && c.window.kind != ardia_state::windows::WindowKind::Incognito
        && order.len() > 1
        && order.contains(&c.window.profile_id)
}

fn stationary_at(c: &Chrome, profile: &ProfileId, slot: usize, position: f32) -> Stationary {
    let window = c.window.id.as_str();
    let order = &c.state.profile_order;
    let before = slot.checked_sub(1).and_then(|at| order.get(at));
    let after = order.get(slot + 1);
    let shift = |other: Option<&ProfileId>| {
        PLAYER_SLOTS
            .with(|slots| {
                let slots = slots.borrow();
                let own = slots.get(&(window.to_owned(), profile.clone()))?;
                let theirs = slots.get(&(window.to_owned(), other?.clone()))?;
                Some(theirs.points - own.points)
            })
            .unwrap_or(0.0)
    };
    stationary_player(
        position,
        slot,
        c.layout.sidebar_width,
        (before.is_some(), after.is_some()),
        (shift(before), shift(after)),
    )
}

pub fn lead_slot(position: f32, pages: usize) -> usize {
    ((position + 0.5).floor().max(0.0) as usize).min(pages.saturating_sub(1))
}

fn note_shown_profile(window: &str, profile: &ProfileId, stationary: bool) {
    let before = SHOWN_PROFILE.with(|shown| {
        shown
            .borrow_mut()
            .insert(window.to_owned(), profile.clone())
    });
    if stationary && before.is_some_and(|before| before != *profile) {
        ardia_telemetry::counts::count("sidebar_player_stayed_across_pages");
    }
}

fn forget_player_slot(window: &str, profile: &ProfileId) {
    PLAYER_SLOTS.with(|slots| {
        slots
            .borrow_mut()
            .remove(&(window.to_owned(), profile.clone()))
    });
}

fn player_slot_probe(window: &str, profile: &ProfileId) -> AnyElement {
    let key = (window.to_owned(), profile.clone());
    gpui::canvas(
        move |bounds, _, _| {
            let top = SlotTop {
                points: crate::scale::points(bounds.top()),
                window: bounds.top(),
            };
            PLAYER_SLOTS.with(|slots| slots.borrow_mut().insert(key, top));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

struct OnSlot {
    slot: (String, ProfileId),
    card: AnyElement,
}

impl gpui::Element for OnSlot {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (self.card.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let shift = PLAYER_SLOTS
            .with(|slots| slots.borrow().get(&self.slot).map(|top| top.window))
            .map_or(gpui::Pixels::ZERO, |top| top - bounds.top());
        window.with_element_offset(gpui::point(gpui::Pixels::ZERO, shift), |window| {
            self.card.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.card.paint(window, cx);
    }
}

fn card_height(p: f32, slot_expanded: bool) -> f32 {
    if slot_expanded {
        EXPANDED_HEIGHT
    } else {
        ROW_HEIGHT + GROWTH * p
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Siblings {
    pub chips: usize,
    pub overflow: usize,
    pub stacked: usize,
}

impl Siblings {
    pub fn of(others: usize, width: f32) -> Siblings {
        let room = ((width - MIN_PILL) / (CHIP + CHIP_GAP)).floor();
        let slots = if room.is_finite() && room > 0.0 {
            (room as usize).min(MAX_CHIPS)
        } else {
            0
        };
        let (chips, overflow) = if others <= slots {
            (others, 0)
        } else if slots == 0 {
            (0, 0)
        } else {
            (slots - 1, others - (slots - 1))
        };
        Siblings {
            chips,
            overflow,
            stacked: others.min(MAX_STACK),
        }
    }

    pub fn slots(self) -> usize {
        self.chips + usize::from(self.overflow > 0)
    }

    pub fn chips_width(self) -> f32 {
        self.slots() as f32 * (CHIP + CHIP_GAP)
    }

    pub fn stack_height(self) -> f32 {
        self.stacked as f32 * (STACK_ROW + STACK_GAP)
    }
}

fn stack_reveal(p: f32, slot_expanded: bool) -> f32 {
    if slot_expanded { 1.0 } else { p }
}

pub fn group_height(p: f32, slot_expanded: bool, siblings: Siblings) -> f32 {
    card_height(p, slot_expanded) + siblings.stack_height() * stack_reveal(p, slot_expanded)
}

pub fn stack_row_bottom(index: usize, card: f32, reveal: f32) -> f32 {
    card + (STACK_GAP + index as f32 * (STACK_ROW + STACK_GAP)) * reveal
}

fn card_width(c: &Chrome) -> f32 {
    (c.layout.sidebar_width - 2.0 * ardia_theme::layout::sidebar::INSET).max(0.0)
}

fn slot_frame(window: &str, profile: &ProfileId, docked: bool, inner: AnyElement) -> AnyElement {
    div()
        .flex_none()
        .relative()
        .pt(px(SLOT_PAD))
        .when(!docked, |this| this.pb(px(SLOT_PAD)))
        .child(player_slot_probe(window, profile))
        .child(inner)
        .into_any_element()
}

pub fn player_height(c: &Chrome, profile: &ProfileId, docked: bool) -> f32 {
    if c.host.sidebar_player_tab(&c.window.id, profile).is_some() {
        SIDEBAR_PLAYER_HEIGHT + if docked { 0.0 } else { SLOT_PAD }
    } else {
        0.0
    }
}

fn group_fill(dark: bool, emphasized: bool) -> Hsla {
    match (dark, emphasized) {
        (true, false) => Hsla::white().opacity(0.1),
        (true, true) => Hsla::white().opacity(0.12),
        (false, false) => Hsla::black().opacity(0.05),
        (false, true) => Hsla::black().opacity(0.07),
    }
}

fn group_stroke(dark: bool) -> Hsla {
    if dark {
        Hsla::white().opacity(0.1)
    } else {
        Hsla::black().opacity(0.1)
    }
}

fn surface(c: &Chrome, corner: f32, lit: bool) -> AnyElement {
    use crate::primitives::glass::{GlassState, control_glass};
    if c.look.glass {
        control_glass(
            c.look,
            corner,
            if lit {
                GlassState::Lit
            } else {
                GlassState::Rest
            },
        )
        .into_any_element()
    } else {
        div()
            .absolute()
            .inset_0()
            .rounded(px(corner))
            .bg(group_fill(c.p.dark, lit))
            .border(px(0.5))
            .border_color(group_stroke(c.p.dark))
            .into_any_element()
    }
}

fn press_overlay(c: &Chrome, group: SharedString, corner: f32) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .rounded(px(corner))
        .bg(c.p.toolbar_hover)
        .opacity(0.0)
        .group_hover(group, |s| s.opacity(1.0))
        .into_any_element()
}

fn session_title(tab: &Tab, session: &Session) -> String {
    if session.now.title.is_empty() {
        tab.display_title()
    } else {
        session.now.title.clone()
    }
}

fn session_artist(tab: &Tab, session: &Session) -> String {
    if session.now.artist.is_empty() {
        ardia_state::omnibox::url::host_of(&tab.url)
    } else {
        session.now.artist.clone()
    }
}

fn art_tile(c: &Chrome, tab: &Tab, session: &Session, side: f32, corner: f32) -> AnyElement {
    let tokens = media_tokens(c);
    let glyph = (side * 0.58).round();
    div()
        .flex_none()
        .size(px(side))
        .rounded(px(corner))
        .overflow_hidden()
        .bg(tokens.art_placeholder)
        .flex()
        .items_center()
        .justify_center()
        .map(|this| match artwork(c, tab, session) {
            Some(image) => this.child(
                img(image)
                    .size(px(side))
                    .rounded(px(corner))
                    .object_fit(ObjectFit::Cover),
            ),
            None => this.child(render_favicon(&c.favicon(tab), glyph, c.p)),
        })
        .into_any_element()
}

type Player = (TabId, Arc<Tab>, Session);

fn chip(
    c: &Chrome,
    key: &str,
    motion_key: &str,
    profile: &ProfileId,
    index: usize,
    (tab_id, tab, session): &Player,
    enabled: bool,
) -> AnyElement {
    let title = session_title(tab, session);
    let group = SharedString::from(format!("{key}:chip-press:{index}"));
    let selector = format!("sidebar-player-chip-{index}");
    let run = switch_to(c, motion_key, profile, tab_id);
    let id = gpui::ElementId::from(SharedString::from(format!("{key}:chip:{index}")));
    let element = div()
        .id(id.clone())
        .debug_selector(move || selector)
        .a11y_button(format!("Switch to {title}"))
        .aria_disabled(!enabled)
        .relative()
        .flex_none()
        .size(px(CHIP))
        .rounded_full()
        .group(group.clone())
        .tooltip(tooltip(title.into(), c.p))
        .child(surface(c, CHIP / 2.0, false))
        .child(press_overlay(c, group.clone(), CHIP / 2.0))
        .child(
            div()
                .id("chip-art")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .when(!crate::sidebar::motion_clock::still(), |this| {
                    this.cursor_pointer().group_active(group, |s| {
                        s.scale(crate::primitives::tokens::press_scale::CONTROL)
                    })
                })
                .child(art_tile(c, tab, session, ART, ART / 2.0)),
        )
        .when(enabled, |this| {
            this.cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    run(window, cx);
                })
        });
    keyboard_switch(c, id, element, enabled, CHIP / 2.0, None)
}

fn overflow_chip(
    c: &Chrome,
    key: &str,
    motion_key: &str,
    profile: &ProfileId,
    count: usize,
    (tab_id, tab, session): &Player,
    enabled: bool,
) -> AnyElement {
    let title = session_title(tab, session);
    let group = SharedString::from(format!("{key}:chip-more-press"));
    let run = switch_to(c, motion_key, profile, tab_id);
    let id = gpui::ElementId::from(SharedString::from(format!("{key}:chip-more")));
    let element = div()
        .id(id.clone())
        .debug_selector(|| "sidebar-player-chip-more".into())
        .a11y_button(format!("{count} more playing, switch to {title}"))
        .aria_disabled(!enabled)
        .relative()
        .flex_none()
        .size(px(CHIP))
        .rounded_full()
        .group(group.clone())
        .tooltip(tooltip(title.into(), c.p))
        .child(surface(c, CHIP / 2.0, false))
        .child(press_overlay(c, group.clone(), CHIP / 2.0))
        .child(
            div()
                .id("chip-more-count")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .when(!crate::sidebar::motion_clock::still(), |this| {
                    this.cursor_pointer().group_active(group, |s| {
                        s.scale(crate::primitives::tokens::press_scale::CONTROL)
                    })
                })
                .child(tabular_label(
                    format!("+{count}"),
                    11.0,
                    14.0,
                    c.p.text_secondary,
                )),
        )
        .when(enabled, |this| {
            this.cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    run(window, cx);
                })
        });
    keyboard_switch(c, id, element, enabled, CHIP / 2.0, None)
}

fn state_glyph(c: &Chrome, tab: &Tab, session: &Session) -> AnyElement {
    let name = if muted(c, tab) {
        "speaker.slash.fill"
    } else if session.now.is_playing() {
        "speaker.wave.2.fill"
    } else {
        "pause.fill"
    };
    symbol(
        c.host.as_ref(),
        name,
        9.0,
        14.0,
        SymbolWeight::Regular,
        c.p.text_secondary,
    )
}

#[allow(clippy::too_many_arguments)]
fn stack_row(
    c: &Chrome,
    key: &str,
    motion_key: &str,
    profile: &ProfileId,
    index: usize,
    (tab_id, tab, session): &Player,
    enabled: bool,
) -> AnyElement {
    let title = session_title(tab, session);
    let artist = session_artist(tab, session);
    let group = SharedString::from(format!("{key}:stack-press:{index}"));
    let selector = format!("sidebar-player-stack-{index}");
    let run = switch_to(c, motion_key, profile, tab_id);
    let id = gpui::ElementId::from(SharedString::from(format!("{key}:stack:{index}")));
    let element = div()
        .id(id.clone())
        .debug_selector(move || selector)
        .a11y_button(format!("Switch to {title}"))
        .aria_disabled(!enabled)
        .relative()
        .size_full()
        .group(group.clone())
        .child(surface(c, radius::panel(), false))
        .child(press_overlay(c, group.clone(), radius::panel()))
        .child(
            div()
                .absolute()
                .inset_0()
                .pl(px(ROW_INSET + 1.0))
                .pr(px(ROW_INSET + 2.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(space::S))
                .child(
                    div()
                        .id("stack-art")
                        .flex_none()
                        .when(!crate::sidebar::motion_clock::still(), |this| {
                            this.cursor_pointer().group_active(group, |s| {
                                s.scale(crate::primitives::tokens::press_scale::CONTROL)
                            })
                        })
                        .child(art_tile(c, tab, session, STACK_ART, radius::control())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(space::S))
                        .child(
                            div()
                                .flex_shrink(1.0)
                                .min_w_0()
                                .truncate()
                                .text_size(px(crate::primitives::tokens::type_size::small()))
                                .line_height(px(TITLE_HEIGHT))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.p.text)
                                .child(title),
                        )
                        .when(!artist.is_empty(), |this| {
                            this.child(
                                div()
                                    .flex_shrink(1.0)
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(crate::primitives::tokens::type_size::caption()))
                                    .line_height(px(ARTIST_HEIGHT))
                                    .text_color(c.p.text_secondary)
                                    .child(artist),
                            )
                        }),
                )
                .child(state_glyph(c, tab, session)),
        )
        .when(enabled, |this| {
            this.cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    run(window, cx);
                })
        });
    keyboard_switch(
        c,
        id,
        element,
        enabled,
        radius::panel(),
        Some((motion_key.to_owned(), index)),
    )
}

#[allow(clippy::too_many_arguments)]
fn icon_button(
    c: &Chrome,
    id: String,
    name: &'static str,
    side: f32,
    glyph: f32,
    tip: &'static str,
    enabled: bool,
    holds: Option<(String, usize)>,
    run: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let (hover, pressed) = (c.p.toolbar_hover, c.p.toolbar_pressed);
    let selector = id.clone();
    let optical_x = if name == "play.fill" { 1.0 } else { 0.0 };
    let id = gpui::ElementId::from(SharedString::from(id));
    let element = div()
        .id(id.clone())
        .a11y_button(tip)
        .aria_disabled(!enabled)
        .debug_selector(move || selector)
        .flex_none()
        .size(px(side))
        .rounded(px(radius::control()))
        .flex()
        .items_center()
        .justify_center()
        .when(enabled, |this| {
            this.hover(move |s| s.bg(hover))
                .active(move |s| s.bg(pressed))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    run(window, cx);
                })
                .tooltip(tooltip(tip.into(), c.p))
        })
        .child(div().relative().left(px(optical_x)).child(symbol(
            c.host.as_ref(),
            name,
            glyph,
            side,
            SymbolWeight::Regular,
            c.p.icon,
        )));
    keyboard_switch(c, id, element, enabled, radius::control(), holds)
}

fn act(c: &Chrome, tab: &TabId, action: MediaAction) -> impl Fn(&mut Window, &mut App) + 'static {
    let host = Arc::clone(c.host);
    let tab = tab.clone();
    move |_, _| host.send(HostCommand::Media(tab.clone(), action))
}

fn play_button(
    c: &Chrome,
    key: &str,
    tab: &TabId,
    playing: bool,
    large: bool,
    enabled: bool,
    holds: Option<(String, usize)>,
) -> AnyElement {
    let (side, glyph) = if large { (26.0, 12.0) } else { (BUTTON, 11.0) };
    icon_button(
        c,
        format!("{key}:play:{large}"),
        if playing { "pause.fill" } else { "play.fill" },
        side,
        glyph,
        if playing { "Pause" } else { "Play" },
        enabled,
        holds,
        act(c, tab, MediaAction::Toggle),
    )
}

fn mute_button(
    c: &Chrome,
    key: &str,
    slot: &str,
    tab: &Tab,
    call: bool,
    enabled: bool,
) -> AnyElement {
    let host = Arc::clone(c.host);
    let tab_for_press = tab.clone();
    icon_button(
        c,
        format!("{key}:{slot}"),
        if muted(c, tab) {
            "speaker.slash.fill"
        } else {
            "speaker.wave.2.fill"
        },
        BUTTON,
        11.0,
        mute_title(c, tab),
        enabled,
        None,
        move |_, _| {
            if call {
                ardia_telemetry::counts::count("media_card_call_mutes");
            }
            toggle_mute(&host, &tab_for_press)
        },
    )
}

fn controls(
    c: &Chrome,
    key: &str,
    motion_key: &str,
    tab: &Tab,
    session: &Session,
    r: Reveal,
    enabled: bool,
) -> AnyElement {
    let tokens = media_tokens(c);
    let icons = transport_icons(&session.now);
    let call = session.now.is_call(c.host.media_access(&tab.id));
    let playing = session.now.is_playing();
    let video = session.now.has_video || c.host.media_pip_open(&tab.id);
    let pip = c.host.media_pip_open(&tab.id);
    let pip_host = Arc::clone(c.host);
    let pip_tab = tab.id.clone();
    let open = pill_openness(key, &tab.id, crate::sidebar::motion_clock::now());
    let live = enabled && !pill_held(key, &tab.id);
    let inner = (card_width(c) - 2.0 * (ROW_INSET + 2.0)).max(0.0);
    let controls_gap = ((inner - TRANSPORT_BUTTONS_WIDTH) / 4.0).clamp(0.0, CONTROLS_GAP);
    let hold = |index: usize| Some((motion_key.to_owned(), index));
    div()
        .px(px(ROW_INSET + 2.0))
        .flex()
        .flex_col()
        .child(div().h(px(SEEK_ROW)).flex().opacity(r.seek).child(time_bar(
            c.host,
            format!("{key}:seek"),
            &tab.id,
            session,
            tokens,
            true,
        )))
        .child(
            div()
                .h(px(CONTROLS_ROW))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .opacity(r.controls)
                .child(div().flex_none().size(px(BUTTON)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(controls_gap))
                        .opacity(1.0 - open)
                        .when(!call, |this| {
                            this.child(icon_button(
                                c,
                                format!("{key}:back"),
                                icons.back,
                                BUTTON,
                                11.0,
                                icons.back_tip,
                                live,
                                hold(BACK_HOLD),
                                act(c, &tab.id, MediaAction::Back),
                            ))
                            .child(play_button(
                                c,
                                key,
                                &tab.id,
                                playing,
                                true,
                                live,
                                hold(PLAY_HOLD),
                            ))
                            .child(icon_button(
                                c,
                                format!("{key}:ahead"),
                                icons.ahead,
                                BUTTON,
                                11.0,
                                icons.ahead_tip,
                                live,
                                hold(AHEAD_HOLD),
                                act(c, &tab.id, MediaAction::Ahead),
                            ))
                        }),
                )
                .child(div().opacity(r.unpinned).map(|this| {
                    if video {
                        let (pip_icon, pip_tip) = pip_control(pip);
                        this.child(icon_button(
                            c,
                            format!("{key}:pip"),
                            pip_icon,
                            BUTTON,
                            11.0,
                            pip_tip,
                            enabled && r.unpinned > 0.0,
                            hold(PIP_HOLD),
                            move |_, _| pip_host.send(HostCommand::ToggleMediaPip(pip_tab.clone())),
                        ))
                    } else {
                        this.child(div().w(px(BUTTON)))
                    }
                })),
        )
        .into_any_element()
}

fn volume_pill(
    c: &Chrome,
    key: &str,
    motion_key: &str,
    tab: &Tab,
    session: &Session,
    call: bool,
    enabled: bool,
) -> AnyElement {
    let motion_key = motion_key.to_owned();
    let host = Arc::clone(c.host);
    let tab_for_press = tab.clone();
    VolumePill {
        host: Arc::clone(c.host),
        key: key.to_owned(),
        selector: "sidebar-player",
        tab: tab.id.clone(),
        page_volume: session.now.volume,
        silenced: muted(c, tab),
        enabled,
        tokens: media_tokens(c),
        look: PillLook {
            side: BUTTON,
            glyph: 11.0,
            icon: c.p.icon,
            rest_alpha: 1.0,
            surface: c.p.toolbar_hover,
            pressed: c.p.toolbar_pressed,
            ring: c.p.form_accent,
        },
        palette: *c.p,
        mute_id: format!("{key}:mute"),
        mute_tip: mute_title(c, tab),
        on_mute: Box::new(move |_, _| {
            if call {
                ardia_telemetry::counts::count("media_card_call_mutes");
            }
            toggle_mute(&host, &tab_for_press)
        }),
        hold: Box::new(move |focused| {
            with_motion(&motion_key, |m| m.hold_row(VOLUME_HOLD, focused))
        }),
        on_release: None,
    }
    .into_any_element()
}

fn row(
    c: &Chrome,
    key: &str,
    tab: &Tab,
    session: &Session,
    r: Reveal,
    step: &Stepped,
    motion_key: Option<&str>,
) -> AnyElement {
    let tokens = media_tokens(c);
    let title = session_title(tab, session);
    let artist = session_artist(tab, session);
    let reset = format!("{title}|{artist}");
    let iterations = if step.want {
        -1
    } else {
        MARQUEE_PASSES_AT_REST
    };
    let art = artwork(c, tab, session);
    let has_artist = !artist.is_empty();
    let id = gpui::ElementId::from(SharedString::from(format!("{key}:row")));
    let element = div()
        .id(id.clone())
        .debug_selector(|| "sidebar-player-row".into())
        .a11y_button("Back to Tab")
        .aria_description(title.clone())
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_row()
        .items_center()
        .mr(px(TRAILING_INSET))
        .cursor_pointer()
        .group(SharedString::from(format!("{key}:row-press")))
        .on_click(c.emit.click(Msg::SwitchToTab(tab.id.clone())))
        .child(
            div()
                .id(gpui::SharedString::from(format!("{key}:art")))
                .debug_selector(|| "sidebar-player-art".into())
                .flex_none()
                .size(px(ART))
                .rounded(px(radius::control()))
                .overflow_hidden()
                .bg(tokens.art_placeholder)
                .flex()
                .items_center()
                .justify_center()
                .tooltip(tooltip("Back to Tab".into(), c.p))
                .group_active(SharedString::from(format!("{key}:row-press")), |s| {
                    s.scale(crate::primitives::tokens::press_scale::CONTROL)
                })
                .map(|this| match art {
                    Some(image) => this.child(
                        img(image)
                            .size(px(ART))
                            .rounded(px(radius::control()))
                            .object_fit(ObjectFit::Cover),
                    ),
                    None => this.child(render_favicon(&c.favicon(tab), 16.0, c.p)),
                }),
        )
        .when(session.now.is_live(), |this| {
            this.child(
                div()
                    .id("live")
                    .a11y(crate::primitives::a11y::Role::Group, "Live")
                    .flex_none()
                    .ml(px(space::M))
                    .size(px(LIVE_DOT))
                    .rounded_full()
                    .bg(c.p.destructive),
            )
        })
        .when(muted(c, tab), |this| {
            this.child(
                div()
                    .flex_none()
                    .ml(px(space::S))
                    .w(px(13.0))
                    .h(px(12.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(symbol(
                        c.host.as_ref(),
                        "speaker.slash.fill",
                        9.0,
                        12.0,
                        SymbolWeight::Regular,
                        c.p.text_secondary,
                    )),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .ml(px(space::S))
                .flex()
                .flex_col()
                .when(has_artist, |this| this.relative().top(px(r.title_drop)))
                .child(
                    div().h(px(TITLE_HEIGHT)).flex().child(
                        marquee(key, &reset, iterations, "title", title)
                            .size(12.0, TITLE_HEIGHT - 1.0)
                            .weight(FontWeight::SEMIBOLD)
                            .color(c.p.text),
                    ),
                )
                .when(has_artist, |this| {
                    this.child(
                        div().h(px(ARTIST_HEIGHT)).flex().opacity(r.artist).child(
                            marquee(key, &reset, iterations, "artist", artist)
                                .size(11.0, ARTIST_HEIGHT)
                                .color(c.p.text_secondary),
                        ),
                    )
                }),
        );
    let Some(motion_key) = motion_key else {
        return element.into_any_element();
    };
    let holds = (step.expanded && step.slot_expanded).then(|| (motion_key.to_owned(), PILL_HOLD));
    keyboard_switch(c, id, element, true, radius::control(), holds)
}

fn sidebar_tick_ms(
    visible: bool,
    position: f64,
    duration: f64,
    playback_rate: f64,
    looping: bool,
    show_elapsed: bool,
) -> Option<u64> {
    if !visible {
        return None;
    }
    let remaining = (duration.is_finite() && duration > 0.0)
        .then(|| next_remaining_tick_ms(duration - position, playback_rate, looping))
        .flatten();
    let elapsed = show_elapsed
        .then(|| next_elapsed_tick_ms(position, Some(duration), playback_rate, looping))
        .flatten();
    match (elapsed, remaining) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn shows_time_left(c: &Chrome, tab: &TabId, session: &Session) -> bool {
    !session.now.is_call(c.host.media_access(tab))
        && session.now.is_playing()
        && session.now.duration.is_some()
}

fn time_left(c: &Chrome, key: &str, tab: &TabId, session: &Session, enabled: bool) -> AnyElement {
    let tokens = media_tokens(c);
    let left = format_time(session.now.duration.unwrap_or(0.0) - session.now.position_at(now_ms()));
    let id = gpui::ElementId::from(SharedString::from(format!("{key}:left")));
    let element = div()
        .id(id.clone())
        .debug_selector(|| "sidebar-player-left".into())
        .a11y_button(format!("{left} left"))
        .aria_disabled(!enabled)
        .aria_description("Pause")
        .h(px(BUTTON))
        .min_w(px(BUTTON))
        .px(px(space::XS))
        .flex()
        .items_center()
        .justify_end()
        .child(tabular_label(
            format!("-{left}"),
            11.0,
            14.0,
            tokens.secondary,
        ))
        .when(enabled, |this| {
            let run = act(c, tab, MediaAction::Toggle);
            this.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    run(window, cx);
                })
        });
    keyboard_switch(c, id, element, enabled, radius::control(), None)
}

fn shown_players(c: &Chrome, profile: &ProfileId) -> Vec<Player> {
    c.host
        .sidebar_player_tabs(&c.window.id, profile)
        .into_iter()
        .filter_map(|tab_id| {
            let tab = c.state.tab(tab_id.as_str())?.clone();
            let session = c.host.media_session(&tab_id)?;
            Some((tab_id, tab, session))
        })
        .collect()
}

fn forget_shown(c: &Chrome, profile: &ProfileId, motion_key: &str) {
    forget_player_slot(c.window.id.as_str(), profile);
    if *profile == c.window.profile_id {
        settle_motion(motion_key);
        SHOWN_PROFILE.with(|shown| shown.borrow_mut().remove(c.window.id.as_str()));
    }
}

pub fn sidebar_player(c: &Chrome, profile: &ProfileId, docked: bool) -> Option<AnyElement> {
    let window = c.window.id.as_str();
    if shares_card(c) {
        return reserved_slot(c, profile, docked);
    }
    let key = format!("sidebar-player:{window}:{profile}");
    let motion_key = motion_key(window, profile, false);
    let players = shown_players(c, profile);
    if players.is_empty() {
        end_seek(&format!("{key}:seek"));
        crate::media::volume::end_drag(&key);
        prune_pills(&key, |_| false);
        forget_shown(c, profile, &motion_key);
        return None;
    }
    if *profile == c.window.profile_id {
        note_shown_profile(window, profile, false);
    }
    let body = card(c, &key, motion_key, docked, profile, players, true);
    Some(slot_frame(window, profile, docked, body))
}

fn reserved_slot(c: &Chrome, profile: &ProfileId, docked: bool) -> Option<AnyElement> {
    let window = c.window.id.as_str();
    let motion_key = motion_key(window, profile, true);
    let players = shown_players(c, profile);
    if players.is_empty() {
        forget_shown(c, profile, &motion_key);
        return None;
    }
    if *profile == c.window.profile_id {
        note_shown_profile(window, profile, true);
    }
    let siblings = Siblings::of(players.len() - 1, card_width(c));
    let now = crate::sidebar::motion_clock::now();
    let height = MOTIONS.with(|m| {
        m.borrow().get(&motion_key).map_or(ROW_HEIGHT, |m| {
            group_height(m.progress(now), m.slot_expanded(), siblings)
        })
    });
    let room = div()
        .debug_selector(|| "sidebar-player-room".into())
        .w_full()
        .h(px(height))
        .into_any_element();
    Some(slot_frame(window, profile, docked, room))
}

pub fn shared_card(
    c: &Chrome,
    position: f32,
    docked_of: impl Fn(&ProfileId) -> bool,
) -> Option<AnyElement> {
    if !shares_card(c) {
        return None;
    }
    let window = c.window.id.as_str();
    let order = &c.state.profile_order;
    let slot = lead_slot(position, order.len());
    let profile = order.get(slot)?;
    let key = motion_key(window, profile, true);
    let players = shown_players(c, profile);
    if players.is_empty() {
        end_seek(&format!("{key}:seek"));
        crate::media::volume::end_drag(&key);
        prune_pills(&key, |_| false);
        return None;
    }
    let docked = docked_of(profile);
    let at = stationary_at(c, profile, slot, position);
    let width = c.layout.sidebar_width;
    let inset = ardia_theme::layout::sidebar::INSET;
    let below = if docked {
        crate::sidebar::docked_footer()
    } else {
        0.0
    };
    let body = card(c, &key, key.clone(), docked, profile, players, at.visible);
    let placed = div()
        .id("sidebar-shared-player")
        .absolute()
        .left(px(inset + (slot as f32 - position) * width + at.dx))
        .w(px((width - 2.0 * inset).max(0.0)))
        .bottom(px(below))
        .pt(px(SLOT_PAD))
        .when(!docked, |this| this.pb(px(SLOT_PAD)))
        .child(
            div()
                .relative()
                .top(px(at.dy))
                .opacity(if at.visible { 1.0 } else { 0.0 })
                .child(body),
        )
        .into_any_element();
    Some(
        OnSlot {
            slot: (window.to_owned(), profile.clone()),
            card: placed,
        }
        .into_any_element(),
    )
}

pub fn step_shared_motion(c: &Chrome, position: f32) {
    if !shares_card(c) {
        return;
    }
    let order = &c.state.profile_order;
    let profile = order
        .get(lead_slot(position, order.len()))
        .unwrap_or(&c.window.profile_id);
    let key = motion_key(c.window.id.as_str(), profile, true);
    let pinnable = shown_players(c, profile)
        .first()
        .is_none_or(|(tab, _, session)| !shows_time_left(c, tab, session));
    stepped(&key, &key, crate::sidebar::motion_clock::now(), pinnable);
}

#[derive(Clone, Copy, Debug)]
struct Stepped {
    p: f32,
    pin: f32,
    expanded: bool,
    slot_expanded: bool,
    pinned: bool,
    moving: bool,
    want: bool,
    switch: f32,
}

fn stepped(key: &str, motion_key: &str, now: Instant, pinnable: bool) -> Stepped {
    let seeking = seek_dragging(&format!("{key}:seek")) || volume_dragging(key);
    with_motion(motion_key, |m| {
        if !pinnable {
            m.clear_pin();
        }
        let want = m.hovered || seeking || m.row_focused();
        m.step(want, now);
        Stepped {
            p: m.progress(now),
            pin: m.pin(now),
            expanded: m.expanded(),
            slot_expanded: m.slot_expanded(),
            pinned: m.pinned(),
            moving: m.moving(now),
            want,
            switch: m.switch_fade(now),
        }
    })
}

fn card(
    c: &Chrome,
    key: &str,
    motion_key: String,
    docked: bool,
    profile: &ProfileId,
    players: Vec<Player>,
    visible: bool,
) -> AnyElement {
    let now = crate::sidebar::motion_clock::now();
    let mut players = players.into_iter();
    let Some((tab_id, tab, session)) = players.next() else {
        return div().into_any_element();
    };
    let others: Vec<Player> = players.collect();
    prune_pills(key, |shown| {
        *shown == tab_id || others.iter().any(|(other, _, _)| other == shown)
    });
    let siblings = Siblings::of(others.len(), card_width(c));
    let opens_by_keyboard = visible && siblings.slots() == 0 && siblings.stacked > 0;
    let call = session.now.is_call(c.host.media_access(&tab_id));
    let video = session.now.has_video || c.host.media_pip_open(&tab_id);
    with_motion(&motion_key, |m| {
        m.keep_rows(siblings.stacked, opens_by_keyboard);
        m.keep_controls(!call, video);
    });
    let show_time_left = shows_time_left(c, &tab_id, &session);
    let step = stepped(key, &motion_key, now, !show_time_left);
    let r = reveal(step.p, step.pin);
    let settled = visible && step.expanded && step.slot_expanded;
    let playing = session.now.is_playing();
    let tick_ms = show_time_left
        .then(|| {
            let duration = session.now.duration.unwrap_or(0.0);
            sidebar_tick_ms(
                visible && c.layout.shown_sidebar().is_some(),
                session.now.position_at(now_ms()),
                duration,
                session.now.rate,
                session.now.looping,
                r.seek > 0.0,
            )
        })
        .flatten();
    let below = if docked { 0.0 } else { HOVER_SLOP };
    let height = card_height(step.p, step.slot_expanded);
    let unfold = stack_reveal(step.p, step.slot_expanded);
    let stack_height = siblings.stack_height();
    let chips_width = siblings.chips_width();
    let shrink = chips_width * (1.0 - step.p.clamp(0.0, 1.0));
    let hover_key = motion_key.clone();
    let trailing_key = motion_key.clone();
    let fill = visible.then(|| surface(c, radius::panel(), step.want));
    let close_host = Arc::clone(c.host);
    let close_tab = tab_id.clone();
    let room = if show_time_left {
        div()
            .px(px(space::XS))
            .child(tabular_label(
                format!("-{}", format_time(session.now.duration.unwrap_or(0.0))),
                11.0,
                14.0,
                gpui::transparent_black(),
            ))
            .into_any_element()
    } else {
        div().w(px(BUTTON)).into_any_element()
    };
    let primary = div()
        .debug_selector(|| "sidebar-player".into())
        .absolute()
        .left_0()
        .bottom_0()
        .right(px(shrink))
        .h(px(height))
        .when_some(tick_ms, |this, every| {
            this.child(ticker(format!("{key}:left"), every))
        })
        .children(fill)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius::panel()))
                .overflow_hidden()
                .opacity(step.switch)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(ROW_HEIGHT + r.controls_lift))
                        .child(controls(c, key, &motion_key, &tab, &session, r, settled)),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top_0()
                        .h(px(ROW_HEIGHT))
                        .pl(px(ROW_INSET))
                        .pr(px(TRAILING_INSET))
                        .flex()
                        .flex_row()
                        .items_center()
                        .child(row(
                            c,
                            key,
                            &tab,
                            &session,
                            r,
                            &step,
                            visible.then_some(motion_key.as_str()),
                        ))
                        .child(
                            div()
                                .debug_selector(|| "sidebar-player-close-slot".into())
                                .relative()
                                .min_w(px(BUTTON + close_corner_inset() - TRAILING_INSET))
                                .h(px(BUTTON))
                                .flex()
                                .items_center()
                                .justify_end()
                                .child(div().invisible().child(room))
                                .child(
                                    div()
                                        .debug_selector(|| "sidebar-player-close".into())
                                        .absolute()
                                        .top(px(close_corner_inset() - (ROW_HEIGHT - BUTTON) / 2.0))
                                        .right(px(close_corner_inset() - TRAILING_INSET))
                                        .opacity(r.closing)
                                        .child(icon_button(
                                            c,
                                            format!("{key}:close"),
                                            "xmark",
                                            BUTTON,
                                            11.0,
                                            "Close Player",
                                            settled,
                                            Some((motion_key.clone(), CLOSE_HOLD)),
                                            move |_, _| {
                                                close_host.send(HostCommand::DismissPlayer(
                                                    close_tab.clone(),
                                                ))
                                            },
                                        )),
                                ),
                        ),
                ),
        )
        .when(r.trailing > 0.0, |this| {
            this.child(
                div()
                    .id(gpui::SharedString::from(format!("{key}:trailing")))
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .h(px(ROW_HEIGHT))
                    .pr(px(TRAILING_INSET))
                    .flex()
                    .items_center()
                    .justify_end()
                    .opacity(r.trailing * step.switch)
                    .when(!show_time_left, |this| {
                        this.on_hover(move |hovered, window, _| {
                            with_motion(&trailing_key, |m| m.trailing_hovered = *hovered);
                            window.refresh();
                        })
                    })
                    .map(|this| {
                        let enabled = visible && (step.pinned || !settled);
                        if call {
                            this.child(mute_button(c, key, "call-mute", &tab, true, enabled))
                        } else if show_time_left {
                            this.child(time_left(c, key, &tab_id, &session, enabled))
                        } else {
                            this.child(play_button(c, key, &tab_id, playing, false, enabled, None))
                        }
                    }),
            )
        });
    let stack_alpha = ramp(unfold, 0.35, 1.0) * step.switch;
    let stack = (visible && stack_alpha > 0.0).then(|| {
        others
            .iter()
            .take(siblings.stacked)
            .enumerate()
            .map(|(index, other)| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(stack_row_bottom(index, height, unfold)))
                    .h(px(STACK_ROW))
                    .opacity(stack_alpha)
                    .child(stack_row(
                        c,
                        key,
                        &motion_key,
                        profile,
                        index,
                        other,
                        step.expanded,
                    ))
                    .into_any_element()
            })
            .collect::<Vec<_>>()
    });
    let opener = opens_by_keyboard
        .then(|| others.first())
        .flatten()
        .map(|next| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(height))
                .child(stack_opener(
                    c,
                    key,
                    &motion_key,
                    profile,
                    others.len(),
                    next,
                ))
        });
    let chips_alpha = (1.0 - ramp(step.p, 0.0, 0.45)) * step.switch;
    let chips = (visible && siblings.slots() > 0 && chips_alpha > 0.0).then(|| {
        div()
            .debug_selector(|| "sidebar-player-chips".into())
            .absolute()
            .right(px(-CHIP_DRIFT * ramp(step.p, 0.0, 0.45)))
            .bottom_0()
            .h(px(ROW_HEIGHT))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(CHIP_GAP))
            .opacity(chips_alpha)
            .children(
                others
                    .iter()
                    .take(siblings.chips)
                    .enumerate()
                    .map(|(index, other)| {
                        chip(c, key, &motion_key, profile, index, other, !step.expanded)
                    }),
            )
            .children(
                others
                    .get(siblings.chips)
                    .filter(|_| siblings.overflow > 0)
                    .map(|next| {
                        overflow_chip(
                            c,
                            key,
                            &motion_key,
                            profile,
                            siblings.overflow,
                            next,
                            !step.expanded,
                        )
                    }),
            )
    });
    let pill_room = if video { BUTTON + CONTROLS_GAP } else { 0.0 };
    let pill_bottom =
        height - (ROW_HEIGHT + r.controls_lift + SEEK_ROW + (CONTROLS_ROW + BUTTON) / 2.0);
    let pill = visible.then(|| {
        div()
            .absolute()
            .left(px(ROW_INSET + 2.0))
            .right(px(shrink + ROW_INSET + 2.0 + pill_room))
            .bottom(px(pill_bottom))
            .h(px(BUTTON))
            .opacity(r.controls * step.switch)
            .child(volume_pill(
                c,
                key,
                &motion_key,
                &tab,
                &session,
                call,
                settled,
            ))
    });
    let zone_right = if step.expanded || siblings.slots() == 0 {
        -HOVER_SLOP
    } else {
        chips_width
    };
    div()
        .debug_selector(|| "sidebar-player-group".into())
        .relative()
        .w_full()
        .h(px(height + stack_height * unfold))
        .child(animating(step.moving))
        .child(
            div()
                .id(gpui::SharedString::from(format!("{key}:hover")))
                .absolute()
                .left(px(-HOVER_SLOP))
                .right(px(zone_right))
                .bottom(px(-below))
                .h(px(if step.expanded {
                    EXPANDED_HEIGHT + stack_height
                } else {
                    ROW_HEIGHT
                } + HOVER_SLOP
                    + below))
                .on_hover(move |hovered, window, _| {
                    with_motion(&hover_key, |m| m.hovered = *hovered);
                    window.refresh();
                }),
        )
        .children(opener)
        .children(stack.into_iter().flatten())
        .child(primary)
        .children(chips)
        .children(pill)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn pages_that_share_the_card_share_one_motion_per_window() {
        let (a, b) = (ProfileId::new("a"), ProfileId::new("b"));
        assert_eq!(motion_key("w", &a, true), motion_key("w", &b, true));
        assert_ne!(motion_key("w", &a, true), motion_key("w2", &a, true));
        assert_ne!(motion_key("w", &a, false), motion_key("w", &b, false));
    }

    #[test]
    fn the_shared_card_holds_still_while_its_page_slides() {
        let width = 240.0;
        for step in 0..=100 {
            let position = 1.0 + step as f32 / 100.0;
            for slot in [1usize, 2] {
                let at = stationary_player(position, slot, width, (true, true), (0.0, 0.0));
                let page_left = (slot as f32 - position) * width;
                assert!(
                    (page_left + at.dx).abs() < 1e-3,
                    "slot {slot} at {position}: the card stays where it was"
                );
            }
        }
    }

    #[test]
    fn only_one_card_draws_throughout_the_swipe_including_its_midpoint() {
        let width = 240.0;
        for step in 0..=1000 {
            let position = 1.0 + step as f32 / 1000.0;
            let outgoing = stationary_player(position, 1, width, (true, true), (0.0, 0.0));
            let incoming = stationary_player(position, 2, width, (true, true), (0.0, 0.0));
            assert_ne!(outgoing.visible, incoming.visible, "at {position}");
        }
        let first = stationary_player(0.4, 0, width, (false, true), (0.0, 0.0));
        assert!(first.visible);
        let banded = stationary_player(-0.3, 0, width, (false, true), (0.0, 0.0));
        assert!(banded.visible);
        assert_eq!(banded.dx, 0.0);
    }

    #[test]
    fn the_card_moves_to_the_next_pages_card_top_as_it_hands_over() {
        let at = stationary_player(0.0, 1, 240.0, (true, true), (-12.0, 30.0));
        assert_eq!(at.dy, -12.0);
        let at = stationary_player(2.0, 1, 240.0, (true, true), (-12.0, 30.0));
        assert_eq!(at.dy, 30.0);
        let at = stationary_player(1.0, 1, 240.0, (true, true), (-12.0, 30.0));
        assert_eq!(at.dy, 0.0);
    }

    #[test]
    fn siblings_fit_beside_the_pill_and_overflow_into_a_count() {
        let roomy = MIN_PILL + 2.0 * (CHIP + CHIP_GAP);
        assert_eq!(
            Siblings::of(0, roomy),
            Siblings {
                chips: 0,
                overflow: 0,
                stacked: 0
            }
        );
        assert_eq!(Siblings::of(1, roomy).chips, 1);
        assert_eq!(Siblings::of(2, roomy).chips, 2);
        let crowded = Siblings::of(4, roomy);
        assert_eq!((crowded.chips, crowded.overflow), (1, 3));
        assert_eq!(crowded.slots(), MAX_CHIPS);
        assert_eq!(crowded.stacked, MAX_STACK);
        let narrow = MIN_PILL + CHIP + CHIP_GAP;
        assert_eq!(Siblings::of(1, narrow).chips, 1);
        let squeezed = Siblings::of(2, narrow);
        assert_eq!((squeezed.chips, squeezed.overflow), (0, 2));
        let tiny = Siblings::of(3, MIN_PILL + CHIP);
        assert_eq!(tiny.slots(), 0, "no chip ever squeezes the pill");
        assert_eq!(tiny.stacked, 3, "they stay reachable from the open card");
        assert_eq!(Siblings::of(2, f32::NAN).slots(), 0);
        for others in 0..8 {
            for width in [120.0, 180.0, 220.0, 260.0, 400.0] {
                let siblings = Siblings::of(others, width);
                assert!(
                    siblings.slots() == 0 || width - siblings.chips_width() >= MIN_PILL,
                    "{others} at {width}"
                );
                assert!(siblings.slots() <= MAX_CHIPS);
                assert!(siblings.chips + siblings.overflow <= others);
            }
        }
    }

    #[test]
    fn the_stack_unfolds_from_the_cards_top_edge() {
        let siblings = Siblings::of(2, 400.0);
        assert_eq!(group_height(0.0, false, siblings), ROW_HEIGHT);
        assert_eq!(
            group_height(1.0, true, siblings),
            EXPANDED_HEIGHT + 2.0 * (STACK_ROW + STACK_GAP)
        );
        assert_eq!(stack_row_bottom(0, ROW_HEIGHT, 0.0), ROW_HEIGHT);
        assert_eq!(stack_row_bottom(1, ROW_HEIGHT, 0.0), ROW_HEIGHT);
        assert_eq!(
            stack_row_bottom(1, EXPANDED_HEIGHT, 1.0),
            EXPANDED_HEIGHT + STACK_GAP + STACK_ROW + STACK_GAP
        );
        let mut last = 0.0;
        for step in 0..=20 {
            let p = step as f32 / 20.0;
            let h = group_height(p, false, siblings);
            assert!(h >= last, "the group only grows while opening");
            last = h;
        }
    }

    #[test]
    fn switching_dims_then_settles_and_reduced_motion_skips_it() {
        let t0 = Instant::now();
        let mut m = Motion::default();
        assert_eq!(m.switch_fade(t0), 1.0);
        m.note_switch(t0);
        assert_eq!(m.switch_fade(t0), SWITCH_FROM);
        assert!(m.moving(t0));
        let done = t0 + Duration::from_millis(SWITCH_MS as u64 + 1);
        assert_eq!(m.switch_fade(done), 1.0);
        assert!(!m.moving(done));
        crate::sidebar::motion_clock::note_still(true);
        let mut still = Motion::default();
        still.note_switch(t0);
        crate::sidebar::motion_clock::note_still(false);
        assert_eq!(still.switch_fade(t0), 1.0);
        assert!(!still.moving(t0));
    }

    #[test]
    fn the_player_grows_by_the_seek_and_control_rows_alone() {
        assert_eq!(EXPANDED_HEIGHT, 94.0);
        assert_eq!(GROWTH, 54.0);
        assert_eq!(SIDEBAR_PLAYER_HEIGHT, 48.0);
    }

    #[test]
    fn reduced_motion_keeps_the_trailing_control_pinned_and_stills_a_running_grow() {
        let t0 = Instant::now();
        let mut running = Motion::default();
        running.step(true, t0);
        crate::sidebar::motion_clock::note_still(true);
        let mid = t0 + Duration::from_millis(50);
        running.step(true, mid);
        let grown = running.progress(mid);
        let mut entered = Motion {
            trailing_hovered: true,
            ..Motion::default()
        };
        entered.step(true, t0);
        crate::sidebar::motion_clock::note_still(false);
        assert_eq!(grown, 1.0, "turning Reduce Motion on mid-grow finishes it");
        assert!(entered.slot_expanded());
        assert!(
            entered.pinned(),
            "a pointer that enters on the trailing control keeps it shown, as with motion"
        );
        crate::sidebar::motion_clock::note_still(true);
        entered.trailing_hovered = false;
        entered.step(true, mid);
        let unpinned = entered.pin(mid);
        crate::sidebar::motion_clock::note_still(false);
        assert_eq!(
            unpinned, 0.0,
            "the trailing control lets go at once, without the unpin fade"
        );
    }

    #[test]
    fn a_focused_stack_row_is_held_until_it_blurs_or_its_row_goes_away() {
        let mut m = Motion::default();
        assert!(!m.row_focused());
        assert!(m.hold_row(1, true));
        assert!(!m.hold_row(1, true), "holding again changes nothing");
        assert!(m.row_focused());
        assert!(m.hold_row(1, false));
        assert!(!m.row_focused(), "a blurred row lets the card collapse");
        m.hold_row(2, true);
        m.keep_rows(3, false);
        assert!(m.row_focused(), "a row still shown keeps its hold");
        m.keep_rows(2, false);
        assert!(!m.row_focused(), "a row no longer shown drops its hold");
        m.hold_row(OPENER_HOLD, true);
        m.keep_rows(0, true);
        assert!(m.row_focused(), "a shown opener keeps its hold");
        m.keep_rows(0, false);
        assert!(!m.row_focused(), "an opener no longer shown drops its hold");
        assert!(!m.hold_row(usize::MAX, true));
    }

    #[test]
    fn a_focused_card_control_is_held_until_it_blurs_or_goes_away() {
        let mut m = Motion::default();
        m.hold_row(CLOSE_HOLD, true);
        m.keep_rows(0, false);
        m.keep_controls(false, false);
        assert!(m.row_focused(), "close is always shown and keeps its hold");
        m.hold_row(CLOSE_HOLD, false);
        m.hold_row(PLAY_HOLD, true);
        m.keep_controls(true, false);
        assert!(m.row_focused(), "a shown play button keeps its hold");
        m.keep_controls(false, true);
        assert!(
            !m.row_focused(),
            "a call hides the transport and drops its hold"
        );
        m.hold_row(PIP_HOLD, true);
        m.keep_controls(true, false);
        assert!(
            !m.row_focused(),
            "Picture in Picture no longer shown drops its hold"
        );
        m.hold_row(VOLUME_HOLD, true);
        m.hold_row(OPENER_HOLD, true);
        m.hold_row(OPENER_HOLD, false);
        m.hold_row(PILL_HOLD, true);
        m.hold_row(VOLUME_HOLD, false);
        assert!(m.row_focused(), "every hold has its own bit");
    }

    #[test]
    fn reduced_motion_grows_and_shrinks_the_player_without_a_slide() {
        crate::sidebar::motion_clock::note_still(true);
        let t0 = Instant::now();
        let mut m = Motion::default();
        m.step(true, t0);
        let grown = m.progress(t0);
        let later = t0 + Duration::from_millis(COLLAPSE_DELAY_MS as u64 + 1);
        m.step(false, t0);
        m.step(false, later);
        let shrunk = m.progress(later);
        crate::sidebar::motion_clock::note_still(false);
        assert_eq!(grown, 1.0);
        assert_eq!(shrunk, 0.0);
    }

    #[test]
    fn hovering_expands_at_once_and_leaving_waits_before_collapsing() {
        let t0 = Instant::now();
        let mut m = Motion::default();
        m.step(true, t0);
        assert!(m.expanded());
        assert_eq!(m.progress(t0), 0.0);
        let done = t0 + Duration::from_millis(221);
        m.step(true, done);
        assert_eq!(m.progress(done), 1.0);
        assert!(m.slot_expanded());
        m.step(false, done);
        assert!(m.expanded());
        let later = done + Duration::from_millis(159);
        m.step(false, later);
        assert!(m.expanded());
        let past = done + Duration::from_millis(161);
        m.step(false, past);
        assert!(!m.expanded());
        assert!(!m.slot_expanded());
        let closed = past + Duration::from_millis(181);
        assert_eq!(m.progress(closed), 0.0);
        assert!(!m.moving(closed));
    }

    #[test]
    fn coming_back_before_the_delay_keeps_it_open() {
        let t0 = Instant::now();
        let mut m = Motion::default();
        m.step(true, t0);
        m.step(true, t0 + Duration::from_millis(300));
        m.step(false, t0 + Duration::from_millis(310));
        m.step(true, t0 + Duration::from_millis(400));
        m.step(false, t0 + Duration::from_millis(500));
        assert!(m.expanded());
    }

    #[test]
    fn the_trailing_control_stays_while_pinned_and_fades_after() {
        let t0 = Instant::now();
        let mut m = Motion {
            trailing_hovered: true,
            ..Motion::default()
        };
        m.step(true, t0);
        assert!(m.pinned());
        assert_eq!(m.pin(t0), 1.0);
        assert_eq!(reveal(1.0, 1.0).trailing, 1.0);
        assert_eq!(reveal(1.0, 1.0).unpinned, 0.0);
        m.trailing_hovered = false;
        m.step(true, t0);
        assert!(!m.pinned());
        assert_eq!(m.pin(t0 + Duration::from_millis(151)), 0.0);
    }

    #[test]
    fn reveals_follow_the_old_interpolations() {
        let rest = reveal(0.0, 0.0);
        assert_eq!(rest.trailing, 1.0);
        assert_eq!(rest.title_drop, 7.0);
        assert_eq!(rest.controls_lift, -48.0);
        assert_eq!(rest.closing, 0.0);
        let open = reveal(1.0, 0.0);
        assert_eq!(open.trailing, 0.0);
        assert_eq!(open.seek, 1.0);
        assert_eq!(open.controls_lift, 0.0);
        assert!((reveal(0.85, 0.0).seek - 0.5).abs() < 1e-6);
    }

    #[test]
    fn hidden_sidebar_player_skips_elapsed_and_remaining_ticks() {
        for expanded in [false, true] {
            assert_eq!(
                sidebar_tick_ms(false, 12.92, 60.9, 1.0, false, expanded),
                None
            );
        }
    }

    #[test]
    fn expanded_sidebar_player_ticks_on_elapsed_and_remaining_boundaries() {
        assert_eq!(
            sidebar_tick_ms(true, 12.92, 60.9, 1.0, false, false),
            Some(995)
        );
        assert_eq!(
            sidebar_tick_ms(true, 12.92, 60.9, 1.0, false, true),
            Some(100)
        );
        assert_eq!(
            sidebar_tick_ms(true, 12.1, 60.9, 1.0, false, false),
            Some(815)
        );
        assert_eq!(
            sidebar_tick_ms(true, 12.1, 60.9, 1.0, false, true),
            Some(815)
        );
        assert_eq!(
            sidebar_tick_ms(true, 5.5, 0.0, 1.0, false, true),
            Some(515),
            "position_at never clamps a zero duration, so the expanded elapsed label keeps ticking"
        );
        assert_eq!(sidebar_tick_ms(true, 5.5, 0.0, 1.0, false, false), None);
    }

    #[test]
    fn trailing_and_pip_are_never_visible_together_for_any_progress_or_pin() {
        for p_step in 0..=20 {
            let p = p_step as f32 / 20.0;
            for pin_step in 0..=20 {
                let pin = pin_step as f32 / 20.0;
                let r = reveal(p, pin);
                assert_eq!(
                    r.trailing * (r.controls * r.unpinned),
                    0.0,
                    "p={p} pin={pin}: trailing={} controls={} unpinned={}",
                    r.trailing,
                    r.controls,
                    r.unpinned
                );
            }
        }
    }

    #[test]
    fn hovering_trailing_after_it_faded_out_mid_expand_never_pins_it_back() {
        let t0 = Instant::now();
        let mut m = Motion::default();
        m.step(true, t0);
        let mid = t0 + Duration::from_millis(140);
        assert!(m.progress(mid) >= TRAILING_FADE_END);
        assert!(!m.slot_expanded());
        m.trailing_hovered = true;
        m.step(true, mid);
        assert!(!m.pinned());
        assert_eq!(m.pin(mid), 0.0);
    }

    #[test]
    fn clearing_pin_drops_hovered_and_pinned_state_immediately() {
        let t0 = Instant::now();
        let mut m = Motion {
            trailing_hovered: true,
            ..Motion::default()
        };
        m.step(true, t0);
        assert!(m.pinned());
        assert_eq!(m.pin(t0), 1.0);
        m.clear_pin();
        assert!(!m.pinned());
        assert_eq!(m.pin(t0), 0.0);
        assert!(!m.moving(t0 + Duration::from_millis(300)));
    }
}
