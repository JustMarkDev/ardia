use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use ardia_state::settings::TabStripMode;
use ardia_state::{BrowserState, ProfileId, TabId, WindowId};
use gpui::{
    AnyElement, FontWeight, IntoElement, ParentElement, ScrollHandle, Styled, div, point,
    prelude::*,
};

use crate::msg::Msg;
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::{IconButton, tooltip};
use crate::primitives::icons::Icon;
use crate::primitives::theme_bridge::hsla;
use crate::scale::px;
use crate::sidebar::row_look::concentric;
use crate::sidebar::strip_layout::*;
use crate::window::chrome::{Chrome, tab_title};

pub const EVEN_CHIP_MAX: f32 = 200.0;
pub const EVEN_CHIP_MIN: f32 = 120.0;
pub const STRIP_COUNT_BOX: f32 = 36.0;
pub const EDGE_PLAYING_BOX: f32 = 22.0;
pub const COUNT_HEIGHT: f32 = 22.0;
pub const COUNT_PAD: f32 = ardia_theme::tokens::space::XS;
pub const SNAP_QUIET: Duration = Duration::from_millis(260);
pub const STRIP_LIST_COMMAND: &str = "ardia.stripListFromCount";

pub const EVEN_LIMITS: WidthLimits = WidthLimits {
    max: EVEN_CHIP_MAX,
    compact_max: Some(COMPACT_CHIP),
};

pub const EVEN_FIT: Fit = Fit {
    selected_min: EVEN_CHIP_MIN,
    titled_min: EVEN_CHIP_MIN,
    compact_min: COMPACT_CHIP,
    limits: EVEN_LIMITS,
};

pub fn strip_room(page_width: f32, new_tab_room: f32) -> f32 {
    page_width + 0.5 - GAP - new_tab_room
}

pub fn fewest_folds(sleepers: &[TabId], fits: impl Fn(&HashSet<TabId>) -> bool) -> Vec<TabId> {
    let first = |k: usize| -> HashSet<TabId> { sleepers[..k].iter().cloned().collect() };
    if fits(&first(0)) {
        return Vec::new();
    }
    let (mut lo, mut hi) = (0usize, sleepers.len());
    if !fits(&first(hi)) {
        return sleepers.to_vec();
    }
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if fits(&first(mid)) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    sleepers[..hi].to_vec()
}

pub fn folded_sleepers(
    entries: &[Entry],
    active: &TabId,
    page_width: f32,
    measures: &Measures,
    sleepers: &[TabId],
) -> Vec<TabId> {
    let limit = strip_room(page_width, measures.new_tab_room);
    let candidates: Vec<TabId> = sleepers.iter().filter(|t| *t != active).cloned().collect();
    fewest_folds(&candidates, |folded| {
        let needs = |t: &TabId| !folded.contains(t);
        let trial = Measures {
            group_chip: measures.group_chip,
            folder_chip: measures.folder_chip,
            needs_title: &needs,
            new_tab_room: measures.new_tab_room,
        };
        layout_strip(entries, active, page_width, &trial, EVEN_FIT, None).tabs_end <= limit
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct SlotSpan {
    pub tabs: Vec<TabId>,
    pub left: f32,
    pub width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StripView {
    pub left: f32,
    pub right: f32,
}

pub fn out_of_view(
    slots: &[SlotSpan],
    view: StripView,
    span_of: &dyn Fn(&TabId) -> Option<(f32, f32)>,
) -> (usize, usize) {
    let (mut left, mut right) = (0, 0);
    let shown = |l: f32, w: f32| l >= view.left - 0.5 && l + w <= view.right + 0.5;
    for slot in slots {
        if shown(slot.left, slot.width) {
            continue;
        }
        if slot.left + slot.width <= view.left || slot.left >= view.right || slot.tabs.len() == 1 {
            if slot.left + slot.width / 2.0 < view.left + (view.right - view.left) / 2.0 {
                left += slot.tabs.len();
            } else {
                right += slot.tabs.len();
            }
            continue;
        }
        for id in &slot.tabs {
            let span = span_of(id).unwrap_or((slot.left, slot.width));
            if shown(span.0, span.1) {
                continue;
            }
            if span.0 < view.left {
                left += 1;
            } else {
                right += 1;
            }
        }
    }
    (left, right)
}

pub fn playing_at_edges(
    slots: &[SlotSpan],
    view: StripView,
    playing: &[TabId],
    span_of: &dyn Fn(&TabId) -> Option<(f32, f32)>,
) -> (Option<TabId>, Option<TabId>) {
    let (mut left, mut right) = (None, None);
    if playing.is_empty() {
        return (left, right);
    }
    for slot in slots {
        for id in slot.tabs.iter().filter(|t| playing.contains(t)) {
            let (l, w) = (slot.tabs.len() > 1)
                .then(|| span_of(id))
                .flatten()
                .unwrap_or((slot.left, slot.width));
            if l + w <= view.left + EDGE_FADE / 2.0 {
                left = Some(id.clone());
            } else if l >= view.right - EDGE_FADE / 2.0 && right.is_none() {
                right = Some(id.clone());
            }
        }
    }
    (left, right)
}

pub fn snap_stops(slots: &[SlotSpan], span_of: &dyn Fn(&TabId) -> Option<(f32, f32)>) -> Vec<f32> {
    let mut stops: Vec<f32> = Vec::new();
    for slot in slots {
        stops.push(slot.left);
        if slot.tabs.len() > 1 {
            stops.extend(
                slot.tabs
                    .iter()
                    .map(|t| span_of(t).map_or(slot.left, |s| s.0)),
            );
        }
    }
    stops.sort_by(f32::total_cmp);
    stops.dedup();
    stops
}

pub struct ModeViewInput<'a> {
    pub even: bool,
    pub genius: bool,
    pub counted: bool,
    pub overflows: bool,
    pub playing: &'a [TabId],
    pub slots: &'a [SlotSpan],
    pub view: StripView,
    pub span_of: &'a dyn Fn(&TabId) -> Option<(f32, f32)>,
}

pub type Edges = (Option<TabId>, Option<TabId>);

pub fn mode_view_of(input: ModeViewInput) -> ((usize, usize), Edges) {
    if !input.even {
        return ((0, 0), (None, None));
    }
    let hidden = if input.counted {
        out_of_view(input.slots, input.view, input.span_of)
    } else {
        (0, 0)
    };
    let edges = if input.genius && input.overflows {
        playing_at_edges(input.slots, input.view, input.playing, input.span_of)
    } else {
        (None, None)
    };
    (hidden, edges)
}

pub fn scroll_anchor(slots: &[SlotSpan], scrolled: f32, clip: f32) -> Anchor {
    if scrolled < 0.5 {
        return Anchor {
            tab: None,
            shift: 0.0,
        };
    }
    let edge = scrolled + clip;
    let slot = slots.iter().find(|s| s.left >= edge - 0.5).or_else(|| {
        slots
            .iter()
            .find(|s| s.left < edge && s.left + s.width > edge)
    });
    match slot {
        Some(slot) => Anchor {
            tab: slot.tabs.first().cloned(),
            shift: slot.left - scrolled,
        },
        None => Anchor {
            tab: None,
            shift: 0.0,
        },
    }
}

pub fn whole_tab_offset(lefts: &[f32], offset: f32, max: f32) -> f32 {
    if offset <= 0.5 || offset >= max - 0.5 {
        return offset;
    }
    let mut best = offset;
    let mut gap = f32::INFINITY;
    for left in lefts {
        let d = (left - offset).abs();
        if d < gap {
            gap = d;
            best = *left;
        }
    }
    best.clamp(0.0, max)
}

pub fn inherit_closed_slot(before: &[TabId], after: &[TabId], folded: &[TabId]) -> Vec<TabId> {
    let kept: HashSet<&TabId> = after.iter().collect();
    let Some(closed_at) = before.iter().position(|t| !kept.contains(t)) else {
        return folded.to_vec();
    };
    let closed_folded = folded.contains(&before[closed_at]);
    let into = after
        .get(closed_at)
        .or_else(|| closed_at.checked_sub(1).and_then(|i| after.get(i)));
    match into {
        Some(into) if !closed_folded && folded.contains(into) => {
            folded.iter().filter(|t| *t != into).cloned().collect()
        }
        _ => folded.to_vec(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FoldCache {
    pub members: String,
    pub page_width: f32,
    pub folded: Vec<TabId>,
}

pub fn should_refold(
    cache: Option<&FoldCache>,
    members: &str,
    page_width: f32,
    active: &TabId,
) -> bool {
    cache.is_none_or(|c| {
        c.members != members || c.page_width != page_width || c.folded.contains(active)
    })
}

pub fn held_folds(
    folded: &[TabId],
    before: Option<&[TabId]>,
    after: &[TabId],
    active: Option<&TabId>,
) -> Vec<TabId> {
    if folded.is_empty() {
        return Vec::new();
    }
    let kept = match before {
        Some(before) => inherit_closed_slot(before, after, folded),
        None => folded.to_vec(),
    };
    kept.into_iter().filter(|t| Some(t) != active).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Anchor {
    pub tab: Option<TabId>,
    pub shift: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StripScroll {
    pub scrolled: f32,
    pub clip: f32,
    pub max: f32,
}

#[derive(Default)]
pub struct ModeState {
    pub cache: Option<FoldCache>,
    pub held: Option<Vec<TabId>>,
    pub closed_to: Option<TabId>,
    pub last_ids: Vec<TabId>,
    pub last_folded: Vec<TabId>,
    pub noted_folds: usize,
    pub shown_active: Option<TabId>,
    pub anchor: Option<Anchor>,
    pub spans: Vec<SlotSpan>,
    pub snap_lefts: Vec<f32>,
    pub snap_turn: u64,
    pub snapping: bool,
    pub blocked: bool,
    pub titles: Option<(usize, usize, HashMap<TabId, String>)>,
    pub title_inputs: Vec<(TabId, String, String)>,
    pub hidden: (usize, usize),
    pub edges: Edges,
}

thread_local! {
    static MODES: RefCell<HashMap<WindowId, ModeState>> = RefCell::new(HashMap::new());
    static SNAP_TURNS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn next_snap_turn() -> u64 {
    SNAP_TURNS.with(|t| {
        t.set(t.get() + 1);
        t.get()
    })
}

pub fn with<R>(window: &WindowId, f: impl FnOnce(&mut ModeState) -> R) -> R {
    MODES.with(|m| f(m.borrow_mut().entry(window.clone()).or_default()))
}

pub struct FoldInput<'a> {
    pub genius: bool,
    pub hovered: bool,
    pub entries: &'a [Entry],
    pub ids: &'a [TabId],
    pub page_width: f32,
    pub active: &'a TabId,
}

fn members_key(entries: &[Entry], ids: &[TabId]) -> String {
    let collapsed: Vec<&str> = entries
        .iter()
        .filter_map(|e| match e {
            Entry::Group {
                id,
                collapsed: true,
                ..
            } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let ids: Vec<&str> = ids.iter().map(TabId::as_str).collect();
    format!("{}|{}", ids.join("\n"), collapsed.join(","))
}

impl ModeState {
    pub fn folds(&mut self, input: FoldInput, fold: impl FnOnce() -> Vec<TabId>) -> Vec<TabId> {
        let had = !self.last_ids.is_empty();
        let closed_while_in = input.hovered && had && input.ids.len() < self.last_ids.len();
        if !input.hovered || input.ids.len() > self.last_ids.len() {
            self.held = None;
        }
        if !input.genius {
            self.cache = None;
            self.held = None;
            self.last_ids = input.ids.to_vec();
            self.last_folded.clear();
            return Vec::new();
        }
        let holding = self.held.is_some();
        let members = members_key(input.entries, input.ids);
        let refold = !holding
            && !closed_while_in
            && should_refold(
                self.cache.as_ref(),
                &members,
                input.page_width,
                input.active,
            );
        let mut folded = if refold {
            let folded = fold();
            self.cache = Some(FoldCache {
                members,
                page_width: input.page_width,
                folded: folded.clone(),
            });
            folded
        } else {
            self.held
                .clone()
                .or_else(|| self.cache.as_ref().map(|c| c.folded.clone()))
                .unwrap_or_default()
        };
        if closed_while_in {
            if self.held.is_none() {
                self.held = Some(self.last_folded.clone());
            }
            self.closed_to = Some(input.active.clone());
        }
        if let Some(held) = &self.held {
            let unfold = (self.closed_to.as_ref() != Some(input.active)).then_some(input.active);
            let before = closed_while_in.then_some(self.last_ids.as_slice());
            let next = held_folds(held, before, input.ids, unfold);
            self.held = Some(next.clone());
            folded = next;
        }
        self.last_ids = input.ids.to_vec();
        self.last_folded = folded.clone();
        folded
    }

    pub fn note_folds(&mut self, folded: usize) {
        if folded != self.noted_folds {
            self.noted_folds = folded;
            if folded > 0 {
                ardia_telemetry::counts::raise("tab_strip_most_folded_sleepers", folded as u64);
            }
        }
    }

    pub fn steer(
        &mut self,
        state: &BrowserState,
        window: &str,
        active: &TabId,
        at: StripScroll,
        hovered: bool,
    ) -> Option<f32> {
        let StripScroll {
            scrolled,
            clip,
            max,
        } = at;
        if self.shown_active.as_ref() == Some(active) {
            return None;
        }
        self.shown_active = Some(active.clone());
        let w = state.window(window)?;
        if ardia_state::strip_mode::strip_mode_of(state, window) != TabStripMode::Genius {
            self.anchor = None;
            return None;
        }
        let profile: &ProfileId = &state.tab(active.as_str())?.profile_id;
        if w.chrome
            .strip_detours
            .get(profile)
            .is_some_and(|d| d.tab == *active)
        {
            self.anchor = Some(scroll_anchor(&self.spans, scrolled, clip));
            return None;
        }
        if w.chrome.strip_returns.get(profile) != Some(active) {
            return None;
        }
        let anchor = self.anchor.take()?;
        if hovered {
            return None;
        }
        match anchor.tab {
            None => Some(0.0),
            Some(tab) => {
                let slot = self.spans.iter().find(|s| s.tabs.contains(&tab))?;
                Some((slot.left - anchor.shift).clamp(0.0, max.max(0.0)))
            }
        }
    }

    pub fn short_titles(&mut self, state: &BrowserState, window: &str) -> &HashMap<TabId, String> {
        let key = (
            std::sync::Arc::as_ptr(&state.tabs) as usize,
            state
                .window(window)
                .map_or(0, |w| std::sync::Arc::as_ptr(w) as usize),
        );
        let fresh = self
            .titles
            .as_ref()
            .is_none_or(|(tabs, w, _)| (*tabs, *w) != key);
        if fresh {
            let inputs = ardia_state::strip_mode::site_title_inputs(state, window);
            let titles = match self.titles.take() {
                Some((_, _, titles)) if inputs == self.title_inputs => titles,
                _ => ardia_state::strip_mode::short_titles_of(&inputs),
            };
            self.title_inputs = inputs;
            self.titles = Some((key.0, key.1, titles));
        }
        &self.titles.as_ref().expect("just filled").2
    }
}

pub fn short_title(window: &WindowId, tab: &TabId) -> Option<String> {
    MODES.with(|m| {
        m.borrow()
            .get(window)
            .and_then(|s| s.titles.as_ref())
            .and_then(|(_, _, t)| t.get(tab).cloned())
    })
}

pub fn forget(window: &WindowId) {
    MODES.with(|m| m.borrow_mut().remove(window));
}

pub fn tracks(window: &WindowId) -> bool {
    MODES.with(|m| m.borrow().contains_key(window))
}

pub fn user_scrolled(
    window: &WindowId,
    scroll: &ScrollHandle,
    w: &mut gpui::Window,
    cx: &mut gpui::App,
) {
    let Some(turn) = with(window, |s| {
        if s.snap_lefts.is_empty() || s.snapping {
            return None;
        }
        s.snap_turn = next_snap_turn();
        Some(s.snap_turn)
    }) else {
        return;
    };
    let key = window.clone();
    let scroll = scroll.clone();
    w.spawn(cx, async move |cx| {
        cx.background_executor().timer(SNAP_QUIET).await;
        let _ = cx.update(|window, cx| {
            let dragging = cx.has_active_drag();
            let target = with(&key, |s| {
                if s.snap_turn != turn || s.blocked || dragging {
                    return None;
                }
                let at = -crate::scale::points(scroll.offset().x);
                let max = max_scroll(&scroll);
                let x = whole_tab_offset(&s.snap_lefts, at, max);
                ((x - at).abs() >= 0.5).then_some(x)
            });
            if let Some(x) = target {
                with(&key, |s| s.snapping = true);
                scroll.set_offset(point(px(-x), px(0.)));
                window.refresh();
                with(&key, |s| s.snapping = false);
            }
        });
    })
    .detach();
}

pub fn max_scroll(scroll: &ScrollHandle) -> f32 {
    crate::scale::points(scroll.max_offset().x).max(0.0)
}

pub fn cancel_snap(window: &WindowId) {
    with(window, |s| {
        if !s.snapping {
            s.snap_turn = next_snap_turn();
        }
    });
}

fn count_tip(left: usize, right: usize) -> String {
    match (left, right) {
        (l, r) if l > 0 && r > 0 => format!("{l} to the left, {r} to the right"),
        (l, _) if l > 0 => format!("{l} to the left"),
        (_, r) => format!("{r} to the right"),
    }
}

pub fn count_label(hidden: usize) -> String {
    if hidden > 999 {
        "999+".to_owned()
    } else {
        hidden.to_string()
    }
}

pub fn strip_count(c: &Chrome, left: usize, right: usize) -> AnyElement {
    let p = *c.p;
    let hidden = left + right;
    let hint = crate::keybindings::hint(c.state, "searchTabs");
    let tip = crate::content::find_bar::with_shortcut(
        &format!("{}. Show every tab", count_tip(left, right)),
        hint,
    );
    let emit = c.emit.clone();
    let radius = concentric(tab_radius(), (ITEM_HEIGHT - COUNT_HEIGHT) / 2.0);
    div()
        .id("strip-tab-count")
        .a11y_button(format!("{hidden} tabs out of view"))
        .debug_selector(|| "strip-tab-count".into())
        .flex_none()
        .ml(px(GAP))
        .w(px(STRIP_COUNT_BOX))
        .h(px(ITEM_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .opacity(if hidden > 0 { 1.0 } else { 0.0 })
        .group("strip-tab-count")
        .when(hidden > 0, |this| {
            this.tooltip(tooltip(tip, c.p)).on_click(move |_, w, cx| {
                cx.stop_propagation();
                emit.send(Msg::command(STRIP_LIST_COMMAND), w, cx);
            })
        })
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .min_w(px(COUNT_HEIGHT))
                .h(px(COUNT_HEIGHT))
                .px(px(COUNT_PAD))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(radius))
                .bg(p.tab_hover)
                .group_hover("strip-tab-count", move |s| s.bg(p.tab_pressed))
                .text_size(px(crate::primitives::tokens::type_size::small()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_secondary)
                .group_hover("strip-tab-count", move |s| s.text_color(p.text))
                .child(count_label(hidden)),
        )
        .into_any_element()
}

pub enum Side {
    Left(f32),
    Right(f32),
}

pub fn edge_playing(c: &Chrome, tab: &TabId, side: Side) -> AnyElement {
    let p = *c.p;
    let tip = c
        .state
        .tab(tab.as_str())
        .map(|t| format!("Playing: {}", tab_title(t)))
        .unwrap_or_default();
    let emit = c.emit.clone();
    let target = tab.clone();
    let radius = concentric(tab_radius(), (ITEM_HEIGHT - EDGE_PLAYING_BOX) / 2.0);
    let base = div()
        .id("strip-edge-playing")
        .debug_selector(|| "strip-edge-playing".into())
        .absolute()
        .top(px(ITEM_TOP + (ITEM_HEIGHT - EDGE_PLAYING_BOX) / 2.0))
        .w(px(EDGE_PLAYING_BOX))
        .h(px(EDGE_PLAYING_BOX))
        .rounded(px(radius))
        .bg(hsla(c.look.theme.window_tint[0]))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
    let placed = match side {
        Side::Left(x) => base.left(px(x + GAP)),
        Side::Right(x) => base.right(px(x + GAP)),
    };
    placed
        .child(
            IconButton::new("strip-edge-playing-button", Icon::Speaker, c.p)
                .square(EDGE_PLAYING_BOX, radius)
                .glyph(12.0)
                .color(p.text_secondary)
                .fills(p.tab_hover, p.tab_pressed)
                .tooltip(tip, c.p)
                .on_click(move |_, w, cx| {
                    ardia_telemetry::counts::count("tab_strip_edge_playing_picks");
                    emit.send(
                        Msg::Store(ardia_state::actions::Action::ActivateTab {
                            tab: target.clone(),
                        }),
                        w,
                        cx,
                    );
                }),
        )
        .into_any_element()
}

pub fn group_member_spans(
    entries: &[Entry],
    slots: &[SlotSpan],
    active: &TabId,
    widths: TabWidths,
    measures: &Measures,
) -> HashMap<TabId, (f32, f32)> {
    let mut out = HashMap::new();
    let rows = entries.iter().filter(|e| !matches!(e, Entry::Dock(_)));
    for (e, slot) in rows.zip(slots.iter()) {
        let Entry::Group {
            id,
            collapsed: false,
            members,
        } = e
        else {
            continue;
        };
        let ws: Vec<f32> = members
            .iter()
            .map(|m| member_width(m, widths, active, measures))
            .collect();
        let g = group_layout((measures.group_chip)(id), &ws, true, None);
        let start = slot.left + (measures.group_chip)(id) + MEMBERS_INSET;
        for ((m, offset), w) in members.iter().zip(g.offsets.iter()).zip(ws.iter()) {
            for tab in m.tabs() {
                out.insert(tab, (start + offset, *w));
            }
        }
    }
    out
}

pub fn list_mode(state: &BrowserState, window: &str) -> TabStripMode {
    ardia_state::strip_mode::strip_mode_of(state, window)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: usize) -> Vec<TabId> {
        (0..n).map(|i| TabId::new(format!("t{i}"))).collect()
    }

    fn tabs(n: usize) -> Vec<Entry> {
        ids(n)
            .into_iter()
            .map(|t| Entry::Member(Member::Tab(t)))
            .collect()
    }

    fn id(s: &str) -> TabId {
        TabId::new(s)
    }

    fn measures(needs: &dyn Fn(&TabId) -> bool) -> Measures<'_> {
        Measures {
            group_chip: &none,
            folder_chip: &none,
            needs_title: needs,
            new_tab_room: NEW_TAB_ROOM,
        }
    }

    fn none(_: &GroupId) -> f32 {
        0.0
    }

    use ardia_state::GroupId;

    fn even(entries: &[Entry], active: &str, page: f32, folded: &[TabId]) -> StripLayout {
        let folded: HashSet<TabId> = folded.iter().cloned().collect();
        let needs = |t: &TabId| !folded.contains(t);
        let m = measures(&needs);
        layout_strip(entries, &id(active), page, &m, EVEN_FIT, None)
    }

    fn width(layout: &StripLayout, tab: &str) -> f32 {
        layout
            .slots
            .iter()
            .find(|s| s.tabs.contains(&id(tab)))
            .map(|s| s.width)
            .unwrap()
    }

    fn all_titled() -> impl Fn(&TabId) -> bool {
        |_: &TabId| true
    }

    #[test]
    fn every_tab_gets_one_width_the_active_tab_included_capped_at_200() {
        let three = even(&tabs(3), "t1", 1440.0, &[]);
        for t in ["t0", "t1", "t2"] {
            assert_eq!(width(&three, t), EVEN_CHIP_MAX);
        }
        let ten = even(&tabs(10), "t4", 1440.0, &[]);
        let w = width(&ten, "t0");
        assert!(w > EVEN_CHIP_MIN && w < EVEN_CHIP_MAX, "{w}");
        for i in 0..10 {
            assert_eq!(width(&ten, &format!("t{i}")), w);
        }
        assert!(ten.tabs_end <= strip_room(1440.0, NEW_TAB_ROOM));
    }

    #[test]
    fn switching_the_active_tab_moves_nothing() {
        let a = even(&tabs(12), "t2", 1300.0, &[]);
        let b = even(&tabs(12), "t9", 1300.0, &[]);
        for (x, y) in a.slots.iter().zip(b.slots.iter()) {
            assert_eq!((x.left, x.width), (y.left, y.width));
        }
    }

    #[test]
    fn past_the_floor_tabs_stay_at_120_and_the_strip_scrolls() {
        for n in [40usize, 200, 500] {
            let strip = even(&tabs(n), "t0", 1440.0, &[]);
            assert_eq!(width(&strip, "t1"), EVEN_CHIP_MIN);
            assert_eq!(width(&strip, "t0"), EVEN_CHIP_MIN);
            assert_eq!(
                strip.tabs_end,
                n as f32 * EVEN_CHIP_MIN + (n - 1) as f32 * GAP
            );
        }
    }

    #[test]
    fn sleepers_fold_longest_idle_first_and_only_as_many_as_needed() {
        let entries = tabs(10);
        let sleepers = vec![id("t7"), id("t3"), id("t5")];
        let page = 10.0 * (EVEN_CHIP_MIN + GAP) + NEW_TAB_ROOM - 40.0;
        let needs = all_titled();
        let m = measures(&needs);
        let folded = folded_sleepers(&entries, &id("t0"), page, &m, &sleepers);
        assert_eq!(folded, vec![id("t7")]);
        let strip = even(&entries, "t0", page, &folded);
        assert_eq!(width(&strip, "t7"), COMPACT_CHIP);
        assert!(width(&strip, "t3") >= EVEN_CHIP_MIN);
        assert!(strip.tabs_end <= strip_room(page, NEW_TAB_ROOM));
        assert!(folded_sleepers(&entries, &id("t0"), 1600.0, &m, &sleepers).is_empty());
        assert_eq!(
            folded_sleepers(&tabs(60), &id("t0"), 1440.0, &m, &sleepers),
            sleepers
        );
    }

    #[test]
    fn the_active_tab_never_folds() {
        let needs = all_titled();
        let m = measures(&needs);
        let folded = folded_sleepers(&tabs(30), &id("t7"), 1440.0, &m, &[id("t7"), id("t3")]);
        assert!(!folded.contains(&id("t7")));
        assert!(folded.contains(&id("t3")));
    }

    #[test]
    fn the_fewest_folds_are_found_by_search() {
        let calls = std::cell::Cell::new(0);
        let order: Vec<TabId> = (0..500).map(|i| TabId::new(format!("s{i}"))).collect();
        let folded = fewest_folds(&order, |set| {
            calls.set(calls.get() + 1);
            set.len() >= 321
        });
        assert_eq!(folded.len(), 321);
        assert!(calls.get() <= 12, "{} layouts", calls.get());
    }

    #[test]
    fn closing_in_a_row_the_tab_sliding_into_the_slot_takes_its_width() {
        let before = vec![id("a"), id("b"), id("c"), id("d")];
        let after = inherit_closed_slot(&before, &[id("a"), id("c"), id("d")], &[id("c")]);
        assert!(!after.contains(&id("c")));
        assert_eq!(
            inherit_closed_slot(&before, &[id("a"), id("b"), id("d")], &[id("c")]),
            vec![id("c")],
            "closing a folded tab unfolds nothing"
        );
        assert_eq!(
            inherit_closed_slot(&before, &[id("a"), id("c"), id("d")], &[id("d")]),
            vec![id("d")]
        );
        let at_end = inherit_closed_slot(
            &[id("a"), id("b"), id("c")],
            &[id("a"), id("b")],
            &[id("b")],
        );
        assert!(
            at_end.is_empty(),
            "at the end the tab before unfolds into it"
        );
        let held = TabWidths {
            chip: COMPACT_CHIP,
            titled: 150.0,
            selected: 150.0,
        };
        let layout = |names: &[&str], folded: &[TabId]| {
            let entries: Vec<Entry> = names
                .iter()
                .map(|n| Entry::Member(Member::Tab(id(n))))
                .collect();
            let folded: HashSet<TabId> = folded.iter().cloned().collect();
            let needs = |t: &TabId| !folded.contains(t);
            let m = measures(&needs);
            layout_strip(&entries, &id("a"), 1000.0, &m, EVEN_FIT, Some(held))
        };
        let run = layout(&["a", "c", "d"], &after);
        let closed_b = layout(&["a", "b", "c", "d"], &[]);
        let right = |l: &StripLayout, i: usize| l.slots[i].left + l.slots[i].width;
        assert_eq!(right(&run, 1), right(&closed_b, 1));
    }

    #[test]
    fn the_count_says_how_many_tabs_are_out_of_view_on_each_side() {
        let slots: Vec<SlotSpan> = (0..20)
            .map(|i| SlotSpan {
                tabs: vec![TabId::new(format!("t{i}"))],
                left: i as f32 * 124.0,
                width: 120.0,
            })
            .collect();
        let no = |_: &TabId| None;
        let view = |left, right| StripView { left, right };
        assert_eq!(out_of_view(&slots, view(0.0, 1240.0), &no), (0, 10));
        assert_eq!(out_of_view(&slots, view(620.0, 1860.0), &no), (5, 5));
        let group = vec![SlotSpan {
            tabs: vec![id("a"), id("b"), id("c")],
            left: 0.0,
            width: 400.0,
        }];
        let spans: HashMap<TabId, (f32, f32)> = [
            (id("a"), (10.0, 120.0)),
            (id("b"), (134.0, 120.0)),
            (id("c"), (258.0, 120.0)),
        ]
        .into_iter()
        .collect();
        let of = |t: &TabId| spans.get(t).copied();
        assert_eq!(out_of_view(&group, view(0.0, 300.0), &of), (0, 1));
    }

    #[test]
    fn an_off_screen_playing_tab_shows_on_the_edge_it_is_past() {
        let slots: Vec<SlotSpan> = (0..30)
            .map(|i| SlotSpan {
                tabs: vec![TabId::new(format!("t{i}"))],
                left: i as f32 * 124.0,
                width: 120.0,
            })
            .collect();
        let view = StripView {
            left: 1240.0,
            right: 2480.0,
        };
        assert_eq!(
            playing_at_edges(&slots, view, &[id("t2"), id("t25")], &|_| None),
            (Some(id("t2")), Some(id("t25")))
        );
        assert_eq!(
            playing_at_edges(&slots, view, &[id("t12")], &|_| None),
            (None, None)
        );
        assert_eq!(
            playing_at_edges(
                &slots,
                StripView {
                    left: 0.0,
                    right: 1240.0
                },
                &[],
                &|_| None
            ),
            (None, None)
        );
    }

    fn wide_group() -> (Vec<SlotSpan>, HashMap<TabId, (f32, f32)>) {
        let slots = vec![
            SlotSpan {
                tabs: ["a", "b", "c", "d", "e", "f"].into_iter().map(id).collect(),
                left: 0.0,
                width: 920.0,
            },
            SlotSpan {
                tabs: vec![id("g")],
                left: 924.0,
                width: 120.0,
            },
        ];
        let spans = [
            ("a", 20.0),
            ("b", 170.0),
            ("c", 320.0),
            ("d", 470.0),
            ("e", 620.0),
            ("f", 770.0),
        ]
        .into_iter()
        .map(|(t, l)| (id(t), (l, 146.0)))
        .collect();
        (slots, spans)
    }

    #[test]
    fn a_playing_tab_inside_a_group_wider_than_the_view_shows_on_the_edge_it_is_past() {
        let (slots, spans) = wide_group();
        let of = |t: &TabId| spans.get(t).copied();
        let view = StripView {
            left: 300.0,
            right: 500.0,
        };
        assert_eq!(
            playing_at_edges(&slots, view, &[id("a")], &of),
            (Some(id("a")), None)
        );
        assert_eq!(
            playing_at_edges(&slots, view, &[id("f")], &of),
            (None, Some(id("f")))
        );
        assert_eq!(
            playing_at_edges(&slots, view, &[id("c")], &of),
            (None, None)
        );
    }

    #[test]
    fn a_scroll_inside_a_wide_expanded_group_settles_on_one_of_its_tabs() {
        let (slots, spans) = wide_group();
        let stops = snap_stops(&slots, &|t: &TabId| spans.get(t).copied());
        assert_eq!(
            stops,
            vec![0.0, 20.0, 170.0, 320.0, 470.0, 620.0, 770.0, 924.0]
        );
        assert_eq!(whole_tab_offset(&stops, 500.0, 2000.0), 470.0);
        assert_eq!(whole_tab_offset(&stops, 860.0, 2000.0), 924.0);
    }

    #[test]
    fn the_return_anchor_holds_inside_a_wide_group_with_nothing_after_it() {
        let trailing = vec![
            SlotSpan {
                tabs: vec![id("t0")],
                left: 0.0,
                width: 120.0,
            },
            SlotSpan {
                tabs: ["a", "b", "c", "d", "e", "f"].into_iter().map(id).collect(),
                left: 124.0,
                width: 2000.0,
            },
        ];
        let anchor = scroll_anchor(&trailing, 800.0, 0.0);
        assert_eq!(
            anchor,
            Anchor {
                tab: Some(id("a")),
                shift: -676.0
            }
        );
        assert_eq!(trailing[1].left - anchor.shift, 800.0);
        assert_eq!(
            scroll_anchor(&trailing, 60.0, 0.0),
            Anchor {
                tab: Some(id("a")),
                shift: 64.0
            }
        );
        assert_eq!(
            scroll_anchor(&trailing, 0.0, 0.0),
            Anchor {
                tab: None,
                shift: 0.0
            }
        );
    }

    #[test]
    fn leaving_the_even_modes_for_classic_clears_the_edge_speaker_and_the_count() {
        let slots: Vec<SlotSpan> = (0..30)
            .map(|i| SlotSpan {
                tabs: vec![TabId::new(format!("t{i}"))],
                left: i as f32 * 124.0,
                width: 120.0,
            })
            .collect();
        let playing = [id("t25")];
        let view = StripView {
            left: 1240.0,
            right: 2480.0,
        };
        let input = |even: bool| ModeViewInput {
            even,
            genius: true,
            counted: true,
            overflows: true,
            playing: &playing,
            slots: &slots,
            view,
            span_of: &|_| None,
        };
        let (hidden, edges) = mode_view_of(input(true));
        assert_eq!(edges.1, Some(id("t25")));
        assert!(hidden.0 > 0);
        assert_eq!(mode_view_of(input(false)), ((0, 0), (None, None)));
    }

    #[test]
    fn a_scroll_settles_on_a_whole_tab_except_at_either_end() {
        let lefts = [0.0, 124.0, 248.0, 372.0];
        assert_eq!(whole_tab_offset(&lefts, 140.0, 400.0), 124.0);
        assert_eq!(whole_tab_offset(&lefts, 200.0, 400.0), 248.0);
        assert_eq!(whole_tab_offset(&lefts, 0.0, 400.0), 0.0);
        assert_eq!(whole_tab_offset(&lefts, 400.0, 400.0), 400.0);
    }

    #[test]
    fn even_widths_round_down_so_rounding_never_folds_a_sleeper_the_row_has_room_for() {
        let entries = tabs(20);
        let sleepers = vec![id("t5"), id("t9")];
        let needs = all_titled();
        let m = measures(&needs);
        for page in 2540..=2600 {
            let page = page as f32;
            if 20.0 * EVEN_CHIP_MIN + 19.0 * GAP > strip_room(page, NEW_TAB_ROOM) {
                continue;
            }
            let plain = even(&entries, "t0", page, &[]);
            assert!(plain.tabs_end <= strip_room(page, NEW_TAB_ROOM), "{page}");
            assert!(
                folded_sleepers(&entries, &id("t0"), page, &m, &sleepers).is_empty(),
                "{page} folded a sleeper"
            );
        }
    }

    #[test]
    fn a_close_in_a_row_keeps_the_fold_set_and_the_next_tab_takes_the_slot() {
        let mut s = ModeState::default();
        let a = ids(5);
        let entries = tabs(5);
        let first = s.folds(
            FoldInput {
                genius: true,
                hovered: true,
                entries: &entries,
                ids: &a,
                page_width: 800.0,
                active: &a[0],
            },
            || vec![a[2].clone(), a[3].clone()],
        );
        assert_eq!(first, vec![a[2].clone(), a[3].clone()]);
        let after: Vec<TabId> = vec![a[0].clone(), a[2].clone(), a[3].clone(), a[4].clone()];
        let left: Vec<Entry> = after
            .iter()
            .cloned()
            .map(|t| Entry::Member(Member::Tab(t)))
            .collect();
        let held = s.folds(
            FoldInput {
                genius: true,
                hovered: true,
                entries: &left,
                ids: &after,
                page_width: 800.0,
                active: &a[0],
            },
            || panic!("a held close never refolds"),
        );
        assert_eq!(
            held,
            vec![a[3].clone()],
            "the folded tab sliding into the closed awake slot takes its width"
        );
        let released = s.folds(
            FoldInput {
                genius: true,
                hovered: false,
                entries: &left,
                ids: &after,
                page_width: 800.0,
                active: &a[0],
            },
            || vec![a[4].clone()],
        );
        assert_eq!(released, vec![a[4].clone()], "leaving the strip refolds");
    }
}
