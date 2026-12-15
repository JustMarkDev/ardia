use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use ardia_state::tabs::Tab;
use ardia_theme::motion::CubicBezier;
use ardia_theme::tokens::{radius, space};
use gpui::{
    AnyElement, App, Div, ElementId, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div,
    prelude::*,
};

use crate::HostCommand;
use crate::icon_picker::symbols::{SymbolWeight, symbol};
use crate::media::rail::HIT;
use crate::media::session::{MediaAction, Session};
use crate::media::speed::SPEEDS;
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::{focus_ring, keyboard_focus, keyboard_only, tooltip};
use crate::primitives::tokens::{line_height, type_size};
use crate::primitives::{hover_fill::pressed_scale, tokens::press_scale};
use crate::scale::px;
use crate::sidebar::motion_clock;
use crate::window::chrome::Chrome;

mod art;
mod card;

pub use card::{Card, card};

pub const ROOMY: f32 = 240.0;
pub const REVEAL_MS: f32 = 220.0;
pub const CONCEAL_MS: f32 = 180.0;
const MIN_GAP: f32 = space::XXS;
const MAX_GAP: f32 = space::XXXL;
const SEEK_DIM: f32 = 0.82;
const PRESSABLE: f32 = 0.5;
const LIVE_DOT: f32 = 6.0;
const GLYPH: f32 = 11.0;
const PLAY_GLYPH: f32 = 16.0;

pub const PLAY_SLOT: usize = 0;
pub const BACK_SLOT: usize = 1;
pub const AHEAD_SLOT: usize = 2;
pub const PIP_SLOT: usize = 3;
pub const CLOSE_SLOT: usize = 4;
pub const SPEED_SLOT: usize = 5;
pub const VOLUME_SLOT: usize = 6;
pub const MUTE_SLOT: usize = 7;
pub const RATE_SLOTS: usize = 8;
pub const SEEK_SLOT: usize = RATE_SLOTS + SPEEDS.len();
pub const ROOT_SLOT: usize = SEEK_SLOT + 1;
pub const SLOTS: usize = ROOT_SLOT + 1;

pub type Hold = Rc<dyn Fn(bool) -> bool>;
pub type Holds = Rc<dyn Fn(usize, bool) -> bool>;
pub type Action = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone, Copy, Debug, Default)]
struct Rest {
    over: bool,
    settled: bool,
}

crate::window::forget::window_state! {
    static RESTS: HashMap<String, Rest> where crate::media::mini_player::player_of;
}

fn settled_under_pointer(key: &str, reveal: f32) -> bool {
    RESTS.with_borrow_mut(|rests| {
        let rest = rests.entry(key.to_owned()).or_default();
        rest.settled = rest.over && (rest.settled || reveal >= PRESSABLE);
        rest.settled
    })
}

fn pointer_presence(key: &str) -> Stateful<Div> {
    let over_key = key.to_owned();
    div()
        .id(SharedString::from(format!("{key}:pointer")))
        .absolute()
        .size_full()
        .on_hover(move |over, window, _| {
            RESTS.with_borrow_mut(|rests| {
                let rest = rests.entry(over_key.clone()).or_default();
                rest.over = *over;
                rest.settled &= *over;
            });
            window.refresh();
        })
        .hover_listener_mode(gpui::HoverListenerMode::InputModalityIndependent)
}

pub fn forget_rest(key: &str) {
    RESTS.with_borrow_mut(|rests| rests.remove(key));
}

pub fn forget_rests(owner: &str) {
    let prefix = format!("{owner}:");
    RESTS.with_borrow_mut(|rests| rests.retain(|key, _| !key.starts_with(&prefix)));
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fade {
    from: f32,
    to: f32,
    started: Option<Instant>,
    span_ms: f32,
}

fn elapsed_ms(since: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(since).as_secs_f32() * 1000.0
}

impl Fade {
    pub fn value(&self, now: Instant) -> f32 {
        let Some(started) = self.started else {
            return self.to;
        };
        if self.span_ms <= 0.0 {
            return self.to;
        }
        let t = (elapsed_ms(started, now) / self.span_ms).clamp(0.0, 1.0);
        self.from + (self.to - self.from) * CubicBezier::HOVER_CARD.ease(f64::from(t)) as f32
    }

    pub fn settled(&self, now: Instant) -> bool {
        self.started
            .is_none_or(|at| self.span_ms <= 0.0 || elapsed_ms(at, now) >= self.span_ms)
    }

    pub fn aim(&mut self, to: f32, span_ms: f32, now: Instant) {
        if motion_clock::still() {
            self.span_ms = 0.0;
        }
        if self.to == to {
            return;
        }
        self.from = self.value(now);
        self.to = to;
        self.started = Some(now);
        self.span_ms = if motion_clock::still() { 0.0 } else { span_ms };
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub pad: f32,
    pub art: f32,
    pub gap: f32,
    pub button: f32,
    pub speed: f32,
    pub title: f32,
    pub title_line: f32,
    pub label: f32,
    pub label_line: f32,
}

pub fn metrics(width: f32) -> Metrics {
    if width >= ROOMY {
        Metrics {
            pad: space::ML,
            art: 48.0,
            gap: space::L,
            button: 24.0,
            speed: 34.0,
            title: type_size::body(),
            title_line: line_height::body(),
            label: type_size::small(),
            label_line: line_height::small(),
        }
    } else {
        Metrics {
            pad: space::M,
            art: 36.0,
            gap: space::M,
            button: 20.0,
            speed: 28.0,
            title: type_size::small(),
            title_line: line_height::small(),
            label: type_size::caption(),
            label_line: line_height::caption(),
        }
    }
}

impl Metrics {
    pub fn height(&self) -> f32 {
        self.art + 2.0 * self.pad
    }

    pub fn column(&self) -> f32 {
        self.pad + self.art + self.gap
    }

    pub fn trailing(&self) -> f32 {
        self.pad + space::XXS
    }

    pub fn span(&self, width: f32) -> f32 {
        (width - self.column() - self.trailing()).max(0.0)
    }

    pub fn rail_top(&self) -> f32 {
        self.pad + self.art * 0.75 - HIT / 2.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Volume,
    Mute,
    Back,
    Play,
    Ahead,
    Pip,
    Close,
}

impl Control {
    fn slot(self) -> usize {
        match self {
            Control::Volume => VOLUME_SLOT,
            Control::Mute => MUTE_SLOT,
            Control::Back => BACK_SLOT,
            Control::Play => PLAY_SLOT,
            Control::Ahead => AHEAD_SLOT,
            Control::Pip => PIP_SLOT,
            Control::Close => CLOSE_SLOT,
        }
    }

    fn transport(self) -> bool {
        matches!(self, Control::Back | Control::Play | Control::Ahead)
    }

    fn kept(self) -> bool {
        matches!(self, Control::Play | Control::Pip | Control::Close)
    }

    fn sound(self) -> bool {
        matches!(self, Control::Volume | Control::Mute)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub left: f32,
    pub span: f32,
    pub over_art: bool,
    pub speed: bool,
    pub placed: Vec<(Control, f32)>,
}

impl Row {
    fn new(
        left: f32,
        span: f32,
        over_art: bool,
        m: Metrics,
        speed: bool,
        shown: &[Control],
    ) -> Row {
        let used = shown.len() as f32 * m.button + if speed { m.speed } else { 0.0 };
        let ends = shown.len() + usize::from(speed);
        let gap = if ends > 1 {
            ((span - used) / (ends - 1) as f32).clamp(0.0, MAX_GAP)
        } else {
            0.0
        };
        let placed = shown
            .iter()
            .enumerate()
            .map(|(at, &control)| (control, at as f32 * (m.button + gap)))
            .collect();
        Row {
            left,
            span,
            over_art,
            speed,
            placed,
        }
    }

    pub fn speed_x(&self, m: Metrics) -> f32 {
        self.span - m.speed
    }

    pub fn has(&self, wanted: Control) -> bool {
        self.placed.iter().any(|(control, _)| *control == wanted)
    }
}

pub fn lay_out(width: f32, m: Metrics, speed: bool, wanted: &[Control]) -> Row {
    let fits = |span: f32, n: usize, speed: bool| {
        n as f32 * m.button + if speed { m.speed } else { 0.0 } <= span + 1e-3
    };
    let beside: Vec<Control> = wanted
        .iter()
        .copied()
        .filter(|control| *control != Control::Play)
        .collect();
    let span = m.span(width);
    if fits(span, beside.len(), speed) {
        return Row::new(m.column(), span, false, m, speed, &beside);
    }
    let full = (width - m.pad - m.trailing()).max(0.0);
    let mut shown = wanted.to_vec();
    for gone in [
        &[Control::Back, Control::Ahead][..],
        &[Control::Volume, Control::Mute],
    ] {
        if fits(full, shown.len(), speed) {
            break;
        }
        shown.retain(|control| !gone.contains(control));
    }
    while !fits(full, shown.len(), speed) {
        let Some(at) = shown.iter().position(|control| !control.kept()) else {
            break;
        };
        shown.remove(at);
    }
    if !fits(full, shown.len(), speed) {
        shown.retain(|control| *control != Control::Pip);
    }
    let speed = speed && fits(full, shown.len(), speed);
    Row::new(m.pad, full, true, m, speed, &shown)
}

fn pill_reach(placed: &[(Control, f32)], end: f32) -> f32 {
    let transport = placed.iter().any(|(control, _)| control.transport());
    let next = placed
        .iter()
        .find(|(control, _)| !control.transport() && !control.sound())
        .map(|(_, x)| *x)
        .filter(|_| transport);
    next.unwrap_or(end) - MIN_GAP
}

pub fn session_title(tab: &Tab, session: &Session) -> String {
    if session.now.title.is_empty() {
        tab.display_title()
    } else {
        session.now.title.clone()
    }
}

pub fn session_artist(tab: &Tab, session: &Session) -> String {
    if session.now.artist.is_empty() {
        ardia_state::omnibox::url::host_of(&tab.url)
    } else {
        session.now.artist.clone()
    }
}

#[derive(IntoElement)]
struct Focusable {
    id: ElementId,
    element: Stateful<Div>,
    enabled: bool,
    corner: f32,
    ring: Hsla,
    hold: Option<Hold>,
    claim: bool,
}

impl RenderOnce for Focusable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = keyboard_focus(&self.id, self.enabled, window, cx);
        if self.claim && self.enabled {
            window.focus(&focus, cx);
        }
        let focused = self.enabled && focus.is_focused(window);
        if let Some(hold) = &self.hold
            && hold(focused)
        {
            window.request_animation_frame();
        }
        keyboard_only(self.element, &focus).when(focused, |this| {
            this.child(focus_ring(self.ring, self.corner, false))
        })
    }
}

pub fn focusable(
    c: &Chrome,
    id: ElementId,
    element: Stateful<Div>,
    enabled: bool,
    corner: f32,
    hold: Option<Hold>,
) -> AnyElement {
    claiming(c, id, element, enabled, corner, hold, false)
}

pub fn claiming(
    c: &Chrome,
    id: ElementId,
    element: Stateful<Div>,
    enabled: bool,
    corner: f32,
    hold: Option<Hold>,
    claim: bool,
) -> AnyElement {
    Focusable {
        id,
        element,
        enabled,
        corner,
        ring: c.p.form_accent,
        hold,
        claim,
    }
    .into_any_element()
}

pub struct Glyph {
    pub id: String,
    pub name: &'static str,
    pub tip: &'static str,
    pub enabled: bool,
    pub hold: Option<Hold>,
}

pub fn button(
    c: &Chrome,
    side: f32,
    glyph: Glyph,
    run: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let Glyph {
        id,
        name,
        tip,
        enabled,
        hold,
    } = glyph;
    let (hover, pressed) = (c.p.toolbar_hover, c.p.toolbar_pressed);
    let selector = id.clone();
    let id = ElementId::from(SharedString::from(id));
    let element = div()
        .id(id.clone())
        .a11y_button(tip)
        .aria_disabled(!enabled)
        .debug_selector(move || selector)
        .relative()
        .flex_none()
        .size(px(side))
        .rounded(px(radius::control()))
        .flex()
        .items_center()
        .justify_center()
        .when(enabled, |this| {
            this.hover(move |s| s.bg(hover))
                .active(move |s| pressed_scale(s.bg(pressed), press_scale::ICON))
                .tooltip(tooltip(tip.into(), c.p))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    run(window, cx);
                    window.refresh();
                })
        })
        .child(symbol(
            c.host.as_ref(),
            name,
            GLYPH,
            side,
            SymbolWeight::Regular,
            c.p.icon,
        ));
    focusable(c, id, element, enabled, radius::control(), hold)
}

fn act(c: &Chrome, tab: &Tab, action: MediaAction) -> impl Fn(&mut Window, &mut App) + 'static {
    let host = std::sync::Arc::clone(c.host);
    let tab = tab.id.clone();
    move |_, _| host.send(HostCommand::Media(tab.clone(), action))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every() -> Vec<Control> {
        vec![
            Control::Volume,
            Control::Back,
            Control::Play,
            Control::Ahead,
            Control::Pip,
            Control::Close,
        ]
    }

    #[test]
    fn every_card_keeps_play_pip_and_close_and_never_overlaps_the_speed() {
        for width in [142.0, 172.0, 200.0, 239.0, 240.0, 320.0, 382.0] {
            let m = metrics(width);
            let row = lay_out(width, m, true, &every());
            for kept in [Control::Pip, Control::Close] {
                assert!(row.has(kept), "{width}: {kept:?}");
            }
            assert_eq!(row.has(Control::Play), row.over_art, "{width}");
            assert!(
                (row.left + row.span - (width - m.trailing())).abs() < 1e-3,
                "{width}: the speed keeps its place"
            );
            for pair in row.placed.windows(2) {
                assert!(pair[1].1 - pair[0].1 >= m.button, "{width}: {pair:?}");
            }
            let last = row.placed.last().map_or(0.0, |(_, x)| x + m.button);
            assert!(last <= row.speed_x(m) + 1e-3, "{width}: {last}");
            assert_eq!(row.has(Control::Back), row.has(Control::Ahead), "{width}");
        }
        let names = |width: f32| -> Vec<Control> {
            let m = metrics(width);
            lay_out(width, m, true, &every())
                .placed
                .into_iter()
                .map(|(c, _)| c)
                .collect()
        };
        let beside: Vec<Control> = every()
            .into_iter()
            .filter(|c| *c != Control::Play)
            .collect();
        assert_eq!(names(320.0), beside);
        assert_eq!(names(240.0), beside);
        assert_eq!(names(172.0), every());
        assert_eq!(
            names(142.0),
            [Control::Volume, Control::Play, Control::Pip, Control::Close]
        );
    }

    #[test]
    fn a_call_keeps_its_mute_beside_the_art_at_every_width() {
        for width in [142.0, 172.0] {
            let m = metrics(width);
            let row = lay_out(
                width,
                m,
                false,
                &[Control::Mute, Control::Pip, Control::Close],
            );
            assert!(!row.over_art && row.has(Control::Mute), "{width}");
        }
    }

    #[test]
    fn the_card_keeps_one_height_and_its_rows_never_overlap() {
        for width in [142.0, 320.0] {
            let m = metrics(width);
            assert!(m.pad + m.button <= m.rail_top() + 1e-3);
            assert!(m.rail_top() + HIT <= m.height());
        }
        assert_eq!(metrics(172.0).height(), 52.0);
        assert_eq!(metrics(320.0).height(), 68.0);
    }
}
