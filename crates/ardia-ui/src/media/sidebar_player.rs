use std::collections::HashMap;
use std::rc::Rc;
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
use crate::media::compact::{
    self, CONCEAL_MS, Card, Fade, Holds, REVEAL_MS, session_artist, session_title,
};
use crate::media::mini_player::{animating, artwork, media_tokens, muted};
use crate::media::rail::seek_dragging;
use crate::media::session::Session;
use crate::media::volume::{prune_pills, volume_dragging};
use crate::msg::Msg;
use crate::primitives::a11y::Accessible;
use crate::primitives::favicon::render_favicon;
use crate::primitives::tokens::press_scale;
use crate::scale::px;
use crate::window::chrome::Chrome;

mod keyboard;

use keyboard::{keyboard_switch, stack_opener, switch_to};

const ROW_INSET: f32 = space::S;
const TITLE_HEIGHT: f32 = 16.0;
const ARTIST_HEIGHT: f32 = 14.0;
const HOVER_SLOP: f32 = space::M;
pub const COLLAPSE_DELAY_MS: f32 = 160.0;
pub const SLOT_PAD: f32 = space::M;
pub const STACK_ROW: f32 = 34.0;
pub const STACK_GAP: f32 = space::S;
pub const MAX_STACK: usize = 3;
const STACK_ART: f32 = 22.0;
const CARD_HOLDS: usize = MAX_STACK;
const OPENER_HOLD: usize = u32::BITS as usize - 1;
pub const SWITCH_MS: f32 = 160.0;
const SWITCH_FROM: f32 = 0.4;

#[derive(Clone, Debug, Default)]
pub struct Motion {
    hovered: bool,
    expanded: bool,
    held: u32,
    collapse_from: Option<Instant>,
    fade: Fade,
    switched: Option<Instant>,
}

fn elapsed_ms(since: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(since).as_secs_f32() * 1000.0
}

impl Motion {
    pub fn progress(&self, now: Instant) -> f32 {
        self.fade.value(now)
    }

    pub fn step(&mut self, want: bool, now: Instant) {
        if want {
            self.collapse_from = None;
            if !self.expanded {
                ardia_telemetry::counts::count("sidebar_player_expands");
                if !self.fade.settled(now) {
                    ardia_telemetry::counts::count("sidebar_player_reopens");
                }
                self.expanded = true;
            }
        } else if self.expanded {
            let since = *self.collapse_from.get_or_insert(now);
            if elapsed_ms(since, now) >= COLLAPSE_DELAY_MS {
                self.collapse_from = None;
                self.expanded = false;
            }
        }
        let (to, span) = if self.expanded {
            (1.0, REVEAL_MS)
        } else {
            (0.0, CONCEAL_MS)
        };
        self.fade.aim(to, span, now);
    }

    pub fn moving(&self, now: Instant) -> bool {
        !self.fade.settled(now)
            || self.collapse_from.is_some()
            || self
                .switched
                .is_some_and(|at| elapsed_ms(at, now) < SWITCH_MS)
    }

    pub fn note_switch(&mut self, now: Instant) {
        self.switched = (!crate::sidebar::motion_clock::still()).then_some(now);
    }

    pub fn switch_fade(&self, now: Instant) -> f32 {
        self.switched.map_or(1.0, |at| {
            let t = f64::from((elapsed_ms(at, now) / SWITCH_MS).clamp(0.0, 1.0));
            SWITCH_FROM + (1.0 - SWITCH_FROM) * CubicBezier::HOVER_CARD.ease(t) as f32
        })
    }

    pub fn expanded(&self) -> bool {
        self.expanded
    }

    pub fn hold(&mut self, index: usize, focused: bool) -> bool {
        let bit = u32::try_from(index)
            .ok()
            .and_then(|shift| 1u32.checked_shl(shift))
            .unwrap_or(0);
        let before = self.held;
        if focused {
            self.held |= bit;
        } else {
            self.held &= !bit;
        }
        before != self.held
    }

    pub fn keep_rows(&mut self, rows: usize, opener: bool) {
        for index in rows..MAX_STACK {
            self.hold(index, false);
        }
        if !opener {
            self.hold(OPENER_HOLD, false);
        }
    }

    pub fn row_focused(&self) -> bool {
        self.held != 0
    }
}

fn ramp(p: f32, from: f32, to: f32) -> f32 {
    ((p - from) / (to - from)).clamp(0.0, 1.0)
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

pub fn stack_height(stacked: usize) -> f32 {
    stacked as f32 * (STACK_ROW + STACK_GAP)
}

pub fn group_height(card: f32, reveal: f32, stacked: usize) -> f32 {
    card + stack_height(stacked) * reveal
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

pub fn card_height(c: &Chrome) -> f32 {
    compact::metrics(card_width(c)).height()
}

pub fn player_height(c: &Chrome, profile: &ProfileId, docked: bool) -> f32 {
    if c.host.sidebar_player_tab(&c.window.id, profile).is_some() {
        card_height(c) + SLOT_PAD + if docked { 0.0 } else { SLOT_PAD }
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
                            this.cursor_pointer()
                                .group_active(group, |s| s.scale(press_scale::CONTROL))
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
        crate::media::mini_player::forget_card(&key);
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
    let stacked = (players.len() - 1).min(MAX_STACK);
    let now = crate::sidebar::motion_clock::now();
    let reveal = MOTIONS.with(|m| m.borrow().get(&motion_key).map_or(0.0, |m| m.progress(now)));
    let height = group_height(card_height(c), reveal, stacked);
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
        crate::media::mini_player::forget_card(&key);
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
    stepped(&key, &key, crate::sidebar::motion_clock::now());
}

#[derive(Clone, Copy, Debug)]
struct Stepped {
    p: f32,
    expanded: bool,
    moving: bool,
    want: bool,
    switch: f32,
}

fn stepped(key: &str, motion_key: &str, now: Instant) -> Stepped {
    let seeking = seek_dragging(&format!("{key}:seek")) || volume_dragging(key);
    with_motion(motion_key, |m| {
        let want = m.hovered || seeking || m.row_focused();
        m.step(want, now);
        Stepped {
            p: m.progress(now),
            expanded: m.expanded(),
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
    let stacked = others.len().min(MAX_STACK);
    let opens_by_keyboard = visible && stacked > 0;
    with_motion(&motion_key, |m| m.keep_rows(stacked, opens_by_keyboard));
    let step = stepped(key, &motion_key, now);
    let width = card_width(c);
    let height = card_height(c);
    let below = if docked { 0.0 } else { HOVER_SLOP };
    let stack_height = stack_height(stacked);
    let hover_key = motion_key.clone();
    let hold_key = motion_key.clone();
    let holds: Holds = Rc::new(move |slot: usize, focused: bool| {
        with_motion(&hold_key, |m| m.hold(CARD_HOLDS + slot, focused))
    });
    let emit = c.emit.clone();
    let back_tab = tab_id.clone();
    let close_host = Arc::clone(c.host);
    let close_tab = tab_id;
    let body = compact::card(
        c,
        Card {
            key,
            selector: "sidebar-player",
            tab: &tab,
            session: &session,
            width,
            reveal: step.p,
            wanted: step.want,
            enabled: visible,
            ticking: visible && c.layout.shown_sidebar().is_some(),
            holds,
            back: Rc::new(move |window: &mut Window, cx: &mut App| {
                emit.send(Msg::SwitchToTab(back_tab.clone()), window, cx)
            }),
            close: Some(Rc::new(move |_: &mut Window, _: &mut App| {
                close_host.send(HostCommand::DismissPlayer(close_tab.clone()))
            })),
            release: None,
        },
    );
    let primary = div()
        .debug_selector(|| "sidebar-player".into())
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(height))
        .children(visible.then(|| surface(c, radius::panel(), step.want)))
        .child(div().absolute().inset_0().opacity(step.switch).child(body));
    let stack_alpha = ramp(step.p, 0.35, 1.0) * step.switch;
    let stack = (visible && stack_alpha > 0.0).then(|| {
        others
            .iter()
            .take(stacked)
            .enumerate()
            .map(|(index, other)| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(stack_row_bottom(index, height, step.p)))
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
    div()
        .debug_selector(|| "sidebar-player-group".into())
        .relative()
        .w_full()
        .h(px(group_height(height, step.p, stacked)))
        .child(animating(step.moving))
        .child(
            div()
                .id(gpui::SharedString::from(format!("{key}:hover")))
                .absolute()
                .left(px(-HOVER_SLOP))
                .right(px(-HOVER_SLOP))
                .bottom(px(-below))
                .h(px(height
                    + if step.expanded { stack_height } else { 0.0 }
                    + HOVER_SLOP
                    + below))
                .on_hover(move |hovered, window, _| {
                    with_motion(&hover_key, |m| m.hovered = *hovered);
                    window.refresh();
                }),
        )
        .children(opener)
        .children(stack.into_iter().flatten())
        .child(primary)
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
    fn the_stack_unfolds_above_a_card_that_never_changes_height() {
        let card = 52.0;
        assert_eq!(group_height(card, 0.0, 2), card);
        assert_eq!(
            group_height(card, 1.0, 2),
            card + 2.0 * (STACK_ROW + STACK_GAP)
        );
        assert_eq!(stack_row_bottom(1, card, 0.0), card);
        assert_eq!(
            stack_row_bottom(1, card, 1.0),
            card + STACK_GAP + STACK_ROW + STACK_GAP
        );
        let mut last = 0.0;
        for step in 0..=20 {
            let h = group_height(card, step as f32 / 20.0, 3);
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
    fn a_focused_row_or_control_holds_the_reveal_until_it_blurs_or_goes_away() {
        let mut m = Motion::default();
        assert!(!m.row_focused());
        assert!(m.hold(1, true));
        assert!(!m.hold(1, true), "holding again changes nothing");
        assert!(m.row_focused());
        assert!(m.hold(1, false));
        assert!(!m.row_focused(), "a blurred row lets the card collapse");
        m.hold(2, true);
        m.keep_rows(3, false);
        assert!(m.row_focused(), "a row still shown keeps its hold");
        m.keep_rows(2, false);
        assert!(!m.row_focused(), "a row no longer shown drops its hold");
        m.hold(OPENER_HOLD, true);
        m.keep_rows(0, true);
        assert!(m.row_focused(), "a shown opener keeps its hold");
        m.keep_rows(0, false);
        assert!(!m.row_focused(), "an opener no longer shown drops its hold");
        m.hold(CARD_HOLDS + compact::SLOTS - 1, true);
        m.keep_rows(0, false);
        assert!(m.row_focused(), "card controls hold on their own bits");
        const { assert!(CARD_HOLDS + compact::SLOTS <= OPENER_HOLD) };
        assert!(!m.hold(usize::MAX, true));
    }

    #[test]
    fn reduced_motion_reveals_and_conceals_without_a_fade() {
        crate::sidebar::motion_clock::note_still(true);
        let t0 = Instant::now();
        let mut m = Motion::default();
        m.step(true, t0);
        let shown = m.progress(t0);
        let later = t0 + Duration::from_millis(COLLAPSE_DELAY_MS as u64 + 1);
        m.step(false, t0);
        m.step(false, later);
        let hidden = m.progress(later);
        crate::sidebar::motion_clock::note_still(false);
        assert_eq!(shown, 1.0);
        assert_eq!(hidden, 0.0);
    }

    #[test]
    fn hovering_reveals_at_once_and_leaving_waits_before_concealing() {
        let t0 = Instant::now();
        let mut m = Motion::default();
        m.step(true, t0);
        assert!(m.expanded());
        assert_eq!(m.progress(t0), 0.0);
        let done = t0 + Duration::from_millis(REVEAL_MS as u64 + 1);
        m.step(true, done);
        assert_eq!(m.progress(done), 1.0);
        m.step(false, done);
        assert!(m.expanded());
        m.step(false, done + Duration::from_millis(159));
        assert!(m.expanded());
        let past = done + Duration::from_millis(161);
        m.step(false, past);
        assert!(!m.expanded());
        let closed = past + Duration::from_millis(CONCEAL_MS as u64 + 1);
        assert_eq!(m.progress(closed), 0.0);
        assert!(!m.moving(closed));
    }

    #[test]
    fn coming_back_before_the_delay_keeps_it_revealed() {
        let t0 = Instant::now();
        let mut m = Motion::default();
        m.step(true, t0);
        m.step(true, t0 + Duration::from_millis(300));
        m.step(false, t0 + Duration::from_millis(310));
        m.step(true, t0 + Duration::from_millis(400));
        m.step(false, t0 + Duration::from_millis(500));
        assert!(m.expanded());
    }
}
