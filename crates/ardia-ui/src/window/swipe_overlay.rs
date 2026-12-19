use std::time::{Duration, Instant};

use ardia_state::{BrowserState, TabId, WindowId};
use ardia_theme::motion::Spring;
use ardia_theme::tokens::{radius, space};
use gpui::Hsla;

use crate::content::nav_buttons::{back_msgs, history_of};
use crate::host::UiHost;
use crate::msg::Msg;
use crate::primitives::tokens::{Curve, Tween, duration};
use crate::sidebar::motion_clock;
use crate::window::layout::Rect;
use crate::window::page_overlays::{HistoryDirection, HistoryItem, NavigationStep, history_items};

mod render;

pub const SWIPE_UNIT: f32 = 75.0;
pub const CAPSULE_SIZE: f32 = 72.0;
pub const CAPSULE_SIZE_CONFIRMED: f32 = 82.0;
pub const CAPSULE_INSET: f32 = 14.0;
pub const RUBBER_COEFFICIENT: f32 = 0.15;
pub const LIST_ROW: f32 = 38.0;
pub const LIST_FOLD_PROGRESS: f32 = 0.75;
pub const ICON: f32 = 28.0;
pub const ICON_CONFIRMED: f32 = 34.0;
pub const LIST_WIDTH: f32 = 200.0;
pub const LIST_PAD: f32 = space::M;
pub const LIST_FAVICON: f32 = ardia_theme::layout::sidebar::ROW_FAVICON;
pub const LIST_IDLE: Duration = duration::SLOWER;
pub const SWIPE_DISMISS_SETTLE: Duration = Duration::from_millis(120);
pub const LIST_MAX: usize = 15;
pub const SNAPPY: Spring = Spring::SPLIT_SIZE;
pub const PILL_SPRING: Spring = Spring::PILL;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipePhase {
    Began,
    Changed,
    Ended,
    Cancelled,
    Swipe,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageSwipe {
    pub tab: TabId,
    pub phase: SwipePhase,
    pub direction: HistoryDirection,
    pub distance: f32,
    pub dy: f32,
    pub velocity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeHaptic {
    LevelChange,
    Generic,
    Alignment,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwipeItem {
    pub title: String,
    pub url: String,
    pub offset: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwipeCommit {
    Step(HistoryDirection),
    Offset(i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeList {
    Open,
    Folded,
    Abandoned,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SwipeEffects {
    pub haptics: Vec<SwipeHaptic>,
    pub commit: Option<(TabId, SwipeCommit)>,
    pub list_open: Option<bool>,
}

pub fn confirmed_wash() -> Hsla {
    crate::primitives::theme_bridge::hsla(ardia_theme::tokens::SWIPE_CONFIRMED_WASH)
}

fn rubber_band(value: f32, limit: f32, dimension: f32) -> f32 {
    if value <= limit {
        return value;
    }
    limit + (1.0 - 1.0 / (((value - limit) * RUBBER_COEFFICIENT) / dimension + 1.0)) * dimension
}

pub fn swipe_progress(distance: f32) -> f32 {
    (distance / SWIPE_UNIT).max(0.0)
}

pub fn capsule_offset(progress: f32, width: f32) -> f32 {
    let limit = width + CAPSULE_INSET;
    rubber_band(progress * limit, limit, limit) - width
}

pub fn list_selection(dy_since_shown: f32, count: usize) -> (usize, f32) {
    let last = count.saturating_sub(1) as f32;
    let rows = dy_since_shown / SWIPE_UNIT;
    let index = rows.round().clamp(0.0, last) as usize;
    let past = if rows < 0.0 {
        rows
    } else if rows > last {
        rows - last
    } else {
        0.0
    };
    let overshoot = past.abs() * SWIPE_UNIT;
    let nudge = if past != 0.0 {
        past.signum() * LIST_ROW * (1.0 - 1.0 / (0.1 * overshoot + 1.0)) * 0.5
    } else {
        0.0
    };
    (index, nudge)
}

fn rows_above_selected(count: usize, selected: usize) -> f32 {
    count.saturating_sub(1).saturating_sub(selected) as f32
}

pub fn list_top(height: f32, count: usize, selected: usize) -> f32 {
    height / 2.0 - LIST_ROW / 2.0 - LIST_PAD - rows_above_selected(count, selected) * LIST_ROW
}

pub fn list_fit(height: f32) -> usize {
    (((height / 2.0 + LIST_ROW / 2.0 - LIST_PAD - 8.0) / LIST_ROW).floor() as usize).max(2)
}

pub fn swipe_items(
    steps: &[NavigationStep],
    direction: HistoryDirection,
    back_to_new_tab: bool,
) -> Vec<SwipeItem> {
    let items: Vec<HistoryItem> = history_items(steps, direction, LIST_MAX);
    let mut out: Vec<SwipeItem> = items
        .into_iter()
        .map(|item| SwipeItem {
            title: item.title,
            url: item.url,
            offset: Some(item.offset),
        })
        .collect();
    if direction == HistoryDirection::Back && back_to_new_tab && out.len() < LIST_MAX {
        out.push(SwipeItem {
            title: "New Tab".into(),
            url: String::new(),
            offset: None,
        });
    }
    out
}

pub fn commit_of(item: &SwipeItem) -> SwipeCommit {
    match item.offset {
        Some(-1) | None => SwipeCommit::Step(HistoryDirection::Back),
        Some(1) => SwipeCommit::Step(HistoryDirection::Forward),
        Some(offset) => SwipeCommit::Offset(offset),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sprung {
    from: f32,
    to: f32,
    started: Option<Instant>,
    spring: ardia_theme::motion::SpringCurve,
    settle: f64,
}

impl Sprung {
    fn at(value: f32) -> Self {
        Sprung {
            from: value,
            to: value,
            started: None,
            spring: SNAPPY.snapshot(),
            settle: 0.0,
        }
    }

    fn progress(&self, now: Instant) -> Option<f32> {
        let started = self.started?;
        let seconds = now.saturating_duration_since(started).as_secs_f64();
        (seconds < self.settle).then(|| self.spring.value(seconds, 0.0) as f32)
    }

    fn value(&self, now: Instant) -> f32 {
        match self.progress(now) {
            Some(t) => self.from + (self.to - self.from) * t,
            None => self.to,
        }
    }

    fn running(&self, now: Instant) -> bool {
        self.progress(now).is_some()
    }

    fn go(&mut self, to: f32, spring: Spring, now: Instant) {
        if (self.to - to).abs() < f32::EPSILON {
            return;
        }
        self.from = self.value(now);
        self.to = to;
        self.spring = spring.snapshot();
        self.settle = self.spring.settling_time(0.001);
        self.started = Some(now);
    }
}

fn delayed(from: f32, to: f32, delay: Duration, now: Instant) -> Tween {
    Tween {
        from,
        to,
        started: Some(now + delay),
        duration: duration::BASE,
        curve: Curve::Exit,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CapsuleFrame<'a> {
    pub back: bool,
    pub left: f32,
    pub top: f32,
    pub w: f32,
    pub h: f32,
    pub fade: f32,
    pub scale: f32,
    pub confirm: f32,
    pub list: f32,
    pub rows: Option<(&'a [SwipeItem], usize)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub tab: TabId,
    pub direction: HistoryDirection,
    pub confirmed: bool,
    pub list: Option<Vec<SwipeItem>>,
    pub selected: usize,
}

#[derive(Clone, Debug)]
pub struct SwipeOverlay {
    shown: Option<Shown>,
    active: bool,
    pane_height: f32,
    height: f32,
    width: f32,
    items: Vec<SwipeItem>,
    list_y: f32,
    last_dy: f32,
    idle_at: Option<Instant>,
    gone_at: Option<Instant>,
    leaving: Vec<SwipeOverlay>,
    folding: Option<(Vec<SwipeItem>, usize)>,
    x: Tween,
    w: Sprung,
    h: Sprung,
    top: Sprung,
    corner: Sprung,
    icon: Sprung,
    pill: Sprung,
    nudge: f32,
    confirm: Tween,
    list: Tween,
    fade: Tween,
    scale: Tween,
}

impl Default for SwipeOverlay {
    fn default() -> Self {
        SwipeOverlay {
            shown: None,
            active: false,
            pane_height: 0.0,
            height: 0.0,
            width: CAPSULE_SIZE,
            items: Vec::new(),
            list_y: 0.0,
            last_dy: 0.0,
            idle_at: None,
            gone_at: None,
            leaving: Vec::new(),
            folding: None,
            x: Tween::at(-CAPSULE_SIZE),
            w: Sprung::at(CAPSULE_SIZE),
            h: Sprung::at(CAPSULE_SIZE),
            top: Sprung::at(0.0),
            corner: Sprung::at(CAPSULE_SIZE / 2.0),
            icon: Sprung::at(1.0),
            pill: Sprung::at(0.0),
            nudge: 0.0,
            confirm: Tween::at(0.0),
            list: Tween::at(0.0),
            fade: Tween::at(1.0),
            scale: Tween::at(1.0),
        }
    }
}

impl SwipeOverlay {
    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    pub fn note_pane(&mut self, pane: Rect) {
        self.pane_height = pane.h;
    }

    pub fn pane_height(&self) -> f32 {
        self.pane_height
    }

    pub fn list_open(&self) -> bool {
        self.active && self.shown.as_ref().is_some_and(|s| s.list.is_some())
    }

    pub fn engaged(&self) -> bool {
        self.active
    }

    pub fn abandon(&mut self, host: &dyn UiHost, window: &WindowId, now: Instant) -> bool {
        if !self.active {
            return false;
        }
        let mut out = SwipeEffects::default();
        self.dismiss(Duration::ZERO, &mut out, now);
        host.note_swipe_list(window, SwipeList::Abandoned);
        ardia_telemetry::counts::count("swipe_overlays_abandoned");
        true
    }

    pub fn outlived_by(
        &self,
        before: &BrowserState,
        after: &BrowserState,
        window: &WindowId,
    ) -> bool {
        self.active
            && swipe_context_changed(before, after, window, self.shown.as_ref().map(|s| &s.tab))
    }

    fn reset(
        &mut self,
        tab: &TabId,
        direction: HistoryDirection,
        items: Vec<SwipeItem>,
        now: Instant,
    ) {
        let height = self.height;
        let pane_height = self.pane_height;
        let mut previous = std::mem::take(self);
        let mut leaving = std::mem::take(&mut previous.leaving);
        if previous.shown.is_some() && !motion_clock::still() {
            if previous.active {
                previous.dismiss(Duration::ZERO, &mut SwipeEffects::default(), now);
            }
            leaving.push(previous);
        }
        leaving.retain(|layer| layer.still_leaving(now));
        *self = SwipeOverlay {
            height,
            pane_height,
            items,
            leaving,
            active: true,
            top: Sprung::at(height / 2.0 - CAPSULE_SIZE / 2.0),
            shown: Some(Shown {
                tab: tab.clone(),
                direction,
                confirmed: false,
                list: None,
                selected: 0,
            }),
            ..SwipeOverlay::default()
        };
    }

    fn still_leaving(&self, now: Instant) -> bool {
        self.gone_at.is_some_and(|at| now < at)
    }

    fn slide_in(&mut self, to: f32, now: Instant) {
        if motion_clock::still() {
            self.x.jump(to);
        } else {
            self.x.retarget(to, duration::fast(), Curve::Enter, now);
        }
    }

    fn confirmed(&self) -> bool {
        self.shown.as_ref().is_some_and(|s| s.confirmed)
    }

    fn layout_to(&mut self, width: f32, height: f32, top: f32, corner: f32, now: Instant) {
        self.width = width;
        self.w.go(width, SNAPPY, now);
        self.h.go(height, SNAPPY, now);
        self.top.go(top, SNAPPY, now);
        self.corner.go(corner, SNAPPY, now);
    }

    fn set_confirmed(&mut self, confirmed: bool, out: &mut SwipeEffects, now: Instant) {
        if self.confirmed() == confirmed {
            return;
        }
        if confirmed {
            out.haptics.push(SwipeHaptic::LevelChange);
        }
        if !self.list_open() {
            let side = if confirmed {
                CAPSULE_SIZE_CONFIRMED
            } else {
                CAPSULE_SIZE
            };
            let height = self.height;
            self.layout_to(side, side, height / 2.0 - side / 2.0, side / 2.0, now);
            let scale = if confirmed {
                ICON_CONFIRMED / ICON
            } else {
                1.0
            };
            self.icon.go(scale, SNAPPY, now);
        }
        self.confirm.retarget(
            if confirmed { 1.0 } else { 0.0 },
            duration::BASE,
            Curve::Fade,
            now,
        );
        if let Some(shown) = self.shown.as_mut() {
            shown.confirmed = confirmed;
        }
    }

    fn present_list(&mut self, out: &mut SwipeEffects, now: Instant) {
        if !self.active || self.list_open() || !self.confirmed() || self.items.len() < 2 {
            return;
        }
        let fit = list_fit(self.height);
        let list: Vec<SwipeItem> = self.items.iter().take(fit).cloned().collect();
        let count = list.len();
        self.list_y = self.last_dy;
        out.haptics.push(SwipeHaptic::Generic);
        self.pill = Sprung::at(rows_above_selected(count, 0) * LIST_ROW);
        let height = self.height;
        self.layout_to(
            LIST_WIDTH,
            count as f32 * LIST_ROW + LIST_PAD * 2.0,
            list_top(height, count, 0),
            radius::sheet(),
            now,
        );
        self.list.retarget(1.0, duration::slow(), Curve::Fade, now);
        self.folding = None;
        if let Some(shown) = self.shown.as_mut() {
            shown.list = Some(list);
            shown.selected = 0;
        }
        ardia_telemetry::counts::count("swipe_history_list_opens");
        out.list_open = Some(true);
    }

    fn fold_list(&mut self, out: &mut SwipeEffects, now: Instant) {
        self.nudge = 0.0;
        let still = motion_clock::still();
        if still {
            self.list.jump(0.0);
        } else {
            self.list.retarget(0.0, duration::base(), Curve::Exit, now);
        }
        if let Some(shown) = self.shown.as_mut() {
            let folded = shown.list.take().map(|list| (list, shown.selected));
            self.folding = folded.filter(|_| !still);
            shown.selected = 0;
        }
        ardia_telemetry::counts::count("swipe_history_list_folds");
        out.list_open = Some(false);
    }

    fn select(&mut self, dy: f32, out: &mut SwipeEffects, now: Instant) {
        let Some(shown) = self.shown.as_mut() else {
            return;
        };
        let Some(count) = shown.list.as_ref().map(Vec::len) else {
            return;
        };
        let (index, nudge) = list_selection(dy - self.list_y, count);
        self.nudge = nudge;
        if index == shown.selected {
            return;
        }
        shown.selected = index;
        out.haptics.push(SwipeHaptic::Alignment);
        self.top
            .go(list_top(self.height, count, index), PILL_SPRING, now);
        self.pill.go(
            rows_above_selected(count, index) * LIST_ROW,
            PILL_SPRING,
            now,
        );
    }

    fn dismiss(&mut self, delay: Duration, out: &mut SwipeEffects, now: Instant) {
        let was_open = self.list_open();
        self.idle_at = None;
        self.active = false;
        let fade = self.fade.value(now);
        let scale = self.scale.value(now);
        self.fade = delayed(fade, 0.0, delay, now);
        self.scale = delayed(scale, 0.01, delay, now);
        self.gone_at = Some(now + delay + duration::BASE);
        if was_open {
            out.list_open = Some(false);
        }
    }

    fn commit(
        &self,
        tab: &TabId,
        direction: HistoryDirection,
        item: Option<&SwipeItem>,
    ) -> (TabId, SwipeCommit) {
        (
            tab.clone(),
            item.map_or(SwipeCommit::Step(direction), commit_of),
        )
    }

    pub fn on_swipe(
        &mut self,
        event: &PageSwipe,
        height: f32,
        items_for: impl FnOnce(HistoryDirection) -> Vec<SwipeItem>,
        now: Instant,
    ) -> SwipeEffects {
        let mut out = SwipeEffects::default();
        self.height = height;
        self.last_dy = event.dy;
        if matches!(event.phase, SwipePhase::Began | SwipePhase::Swipe) {
            let was_open = self.list_open();
            self.reset(&event.tab, event.direction, items_for(event.direction), now);
            if was_open {
                out.list_open = Some(false);
            }
        }
        if !self.active || self.shown.as_ref().is_none_or(|s| s.tab != event.tab) {
            return out;
        }
        let direction = event.direction;
        match event.phase {
            SwipePhase::Swipe => {
                self.set_confirmed(true, &mut out, now);
                self.slide_in(CAPSULE_INSET, now);
                out.commit = Some(self.commit(&event.tab, direction, None));
                self.dismiss(SWIPE_DISMISS_SETTLE, &mut out, now);
                return out;
            }
            SwipePhase::Cancelled => {
                self.dismiss(Duration::ZERO, &mut out, now);
                return out;
            }
            SwipePhase::Ended => {
                let target = self
                    .shown
                    .as_ref()
                    .and_then(|s| s.list.as_ref().and_then(|l| l.get(s.selected)))
                    .cloned();
                if target.is_some() || self.confirmed() {
                    out.commit = Some(self.commit(&event.tab, direction, target.as_ref()));
                }
                self.dismiss(Duration::ZERO, &mut out, now);
                return out;
            }
            SwipePhase::Began | SwipePhase::Changed => {}
        }
        let progress = swipe_progress(event.distance);
        if self.list_open() && progress < LIST_FOLD_PROGRESS {
            self.fold_list(&mut out, now);
        }
        if self.list_open() {
            self.select(event.dy, &mut out, now);
        } else {
            self.set_confirmed(progress >= 1.0, &mut out, now);
        }
        self.x.jump(capsule_offset(progress, self.width));
        self.idle_at = (self.confirmed() && !self.list_open()).then(|| now + LIST_IDLE);
        out
    }

    pub fn tick(&mut self, now: Instant) -> SwipeEffects {
        let mut out = SwipeEffects::default();
        if self.idle_at.is_some_and(|at| now >= at) {
            self.idle_at = None;
            self.present_list(&mut out, now);
        }
        if self.gone_at.is_some_and(|at| now >= at) {
            self.gone_at = None;
            self.shown = None;
        }
        if self.folding.is_some() && !self.list.running(now) {
            self.folding = None;
        }
        self.leaving.retain(|layer| layer.still_leaving(now));
        out
    }

    pub fn animating(&self, now: Instant) -> bool {
        !self.leaving.is_empty()
            || (self.shown.is_some()
                && (self.idle_at.is_some()
                    || self.gone_at.is_some()
                    || self.x.running(now)
                    || self.w.running(now)
                    || self.h.running(now)
                    || self.top.running(now)
                    || self.corner.running(now)
                    || self.icon.running(now)
                    || self.pill.running(now)
                    || self.confirm.running(now)
                    || self.list.running(now)
                    || self.fade.running(now)
                    || self.scale.running(now)))
    }

    fn layers(&self) -> impl Iterator<Item = &SwipeOverlay> {
        self.leaving.iter().chain(std::iter::once(self))
    }

    fn frame(&self, pane_w: f32, now: Instant) -> Option<CapsuleFrame<'_>> {
        let shown = self.shown.as_ref()?;
        let back = shown.direction != HistoryDirection::Forward;
        let w = self.w.value(now);
        let x = self.x.value(now);
        let list = self.list.value(now);
        let rows = shown
            .list
            .as_deref()
            .map(|items| (items, shown.selected))
            .or_else(|| {
                self.folding
                    .as_ref()
                    .filter(|_| list > 0.0)
                    .map(|(items, selected)| (items.as_slice(), *selected))
            });
        Some(CapsuleFrame {
            back,
            left: if back { x } else { pane_w - x - w },
            top: self.top.value(now) + self.nudge,
            w,
            h: self.h.value(now),
            fade: self.fade.value(now).clamp(0.0, 1.0),
            scale: self.scale.value(now).max(0.0),
            confirm: self.confirm.value(now),
            list,
            rows,
        })
    }

    pub fn frames(&self, pane_w: f32, now: Instant) -> Vec<CapsuleFrame<'_>> {
        self.layers()
            .filter_map(|layer| layer.frame(pane_w, now))
            .collect()
    }
}

pub const SHADOW_BLUR: f32 = ardia_theme::tokens::shadow::POPOVER.radius;
pub const SHADOW_OFFSET_Y: f32 = ardia_theme::tokens::shadow::POPOVER.offset[1];
pub const SHADOW_ROOM: f32 = 3.0 * SHADOW_BLUR + SHADOW_OFFSET_Y;

pub fn shadow_clip(left: f32, top: f32, w: f32, h: f32, pane_w: f32, pane_h: f32) -> Option<Rect> {
    pane_clip(left, top, w, h, pane_w, pane_h)?;
    pane_clip(
        left - SHADOW_ROOM,
        top - SHADOW_ROOM,
        w + 2.0 * SHADOW_ROOM,
        h + 2.0 * SHADOW_ROOM,
        pane_w,
        pane_h,
    )
}

pub fn pane_clip(left: f32, top: f32, w: f32, h: f32, pane_w: f32, pane_h: f32) -> Option<Rect> {
    let x = left.max(0.0);
    let y = top.max(0.0);
    let right = (left + w).min(pane_w);
    let bottom = (top + h).min(pane_h);
    (right > x && bottom > y).then(|| Rect::new(x, y, right - x, bottom - y))
}

pub fn items_for<'a>(
    host: &'a dyn UiHost,
    tab: &'a TabId,
) -> impl FnOnce(HistoryDirection) -> Vec<SwipeItem> + 'a {
    move |direction| {
        swipe_items(
            &host.navigation_steps(tab),
            direction,
            host.back_to_new_tab(tab),
        )
    }
}

pub fn swipe_context_changed(
    before: &BrowserState,
    after: &BrowserState,
    window: &WindowId,
    swiped: Option<&TabId>,
) -> bool {
    let context = |state: &BrowserState| {
        (
            state.active_tab(window.as_str()).map(|tab| tab.id.clone()),
            state.window(window.as_str()).map(|w| w.profile_id.clone()),
        )
    };
    let swiped_gone = swiped.is_some_and(|tab| {
        after
            .tab(tab.as_str())
            .is_none_or(|tab| &tab.window_id != window)
    });
    swiped_gone || context(before) != context(after)
}

pub fn back_closes(state: &BrowserState, host: &dyn UiHost, tab: Option<&TabId>) -> bool {
    tab.and_then(|t| state.tab(t.as_str()))
        .is_some_and(|t| history_of(state, t, host).back_closes)
}

pub fn effects_msgs(
    state: &BrowserState,
    host: &dyn UiHost,
    window: &WindowId,
    out: SwipeEffects,
) -> Vec<Msg> {
    for haptic in out.haptics {
        host.swipe_haptic(haptic);
    }
    if let Some(open) = out.list_open {
        let list = if open {
            SwipeList::Open
        } else {
            SwipeList::Folded
        };
        host.note_swipe_list(window, list);
    }
    let Some((tab, commit)) = out.commit else {
        return Vec::new();
    };
    match commit {
        SwipeCommit::Step(HistoryDirection::Back) => state
            .tab(tab.as_str())
            .map(|t| back_msgs(state, t, host.back_to_new_tab(&tab)))
            .unwrap_or_default(),
        SwipeCommit::Step(HistoryDirection::Forward) => vec![Msg::Forward(tab)],
        SwipeCommit::Offset(offset) => {
            host.send(crate::HostCommand::GoToOffset(tab, offset));
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swipe(phase: SwipePhase, distance: f32, dy: f32) -> PageSwipe {
        PageSwipe {
            tab: TabId::new("t"),
            phase,
            direction: HistoryDirection::Back,
            distance,
            dy,
            velocity: 0.0,
        }
    }

    fn step(
        o: &mut SwipeOverlay,
        phase: SwipePhase,
        distance: f32,
        count: usize,
        now: Instant,
    ) -> SwipeEffects {
        o.on_swipe(&swipe(phase, distance, 0.0), 600.0, |_| items(count), now)
    }

    fn items(n: usize) -> Vec<SwipeItem> {
        (0..n)
            .map(|i| SwipeItem {
                title: format!("Page {i}"),
                url: format!("https://e.com/{i}"),
                offset: Some(-(i as i32) - 1),
            })
            .collect()
    }

    #[test]
    fn the_capsule_follows_the_fingers_then_rubber_bands() {
        assert_eq!(swipe_progress(-5.0), 0.0);
        assert_eq!(swipe_progress(75.0), 1.0);
        assert_eq!(capsule_offset(0.0, CAPSULE_SIZE), -CAPSULE_SIZE);
        assert!((capsule_offset(1.0, CAPSULE_SIZE) - CAPSULE_INSET).abs() < 1e-4);
        let far = capsule_offset(4.0, CAPSULE_SIZE);
        assert!(far > CAPSULE_INSET && far < CAPSULE_INSET + 86.0 * 0.5);
    }

    #[test]
    fn the_list_selection_rounds_rows_and_nudges_past_the_ends() {
        assert_eq!(list_selection(0.0, 3), (0, 0.0));
        assert_eq!(list_selection(80.0, 3).0, 1);
        assert_eq!(list_selection(400.0, 3).0, 2);
        assert!(list_selection(400.0, 3).1 > 0.0);
        assert!(list_selection(-60.0, 3).1 < 0.0);
        assert!(list_selection(-6000.0, 3).1 > -LIST_ROW / 2.0);
        assert_eq!(list_fit(100.0), 2);
        assert_eq!(list_fit(800.0), 10);
        assert_eq!(list_top(800.0, 1, 0), 400.0 - 19.0 - 8.0);
    }

    #[test]
    fn a_swipe_past_one_unit_confirms_and_commits_on_release() {
        let now = Instant::now();
        let mut o = SwipeOverlay::default();
        step(&mut o, SwipePhase::Began, 5.0, 1, now);
        assert!(o.shown().is_some_and(|s| !s.confirmed));
        let out = step(&mut o, SwipePhase::Changed, 80.0, 1, now);
        assert_eq!(out.haptics, vec![SwipeHaptic::LevelChange]);
        assert!(o.shown().unwrap().confirmed);
        let out = step(&mut o, SwipePhase::Ended, 80.0, 1, now);
        assert_eq!(
            out.commit,
            Some((TabId::new("t"), SwipeCommit::Step(HistoryDirection::Back)))
        );
        assert!(o.shown().is_some());
        o.tick(now + Duration::from_millis(200));
        assert!(o.shown().is_none());
    }

    #[test]
    fn a_short_swipe_goes_nowhere() {
        let now = Instant::now();
        let mut o = SwipeOverlay::default();
        step(&mut o, SwipePhase::Began, 5.0, 3, now);
        step(&mut o, SwipePhase::Changed, 60.0, 3, now);
        let out = step(&mut o, SwipePhase::Ended, 60.0, 3, now);
        assert_eq!(out.commit, None);
    }

    #[test]
    fn holding_a_confirmed_swipe_opens_the_list_and_scrolling_picks_a_row() {
        let now = Instant::now();
        let mut o = SwipeOverlay::default();
        step(&mut o, SwipePhase::Began, 5.0, 4, now);
        step(&mut o, SwipePhase::Changed, 90.0, 4, now);
        assert!(o.tick(now + Duration::from_millis(299)).list_open.is_none());
        let later = now + LIST_IDLE;
        let out = o.tick(later);
        assert_eq!(out.list_open, Some(true));
        assert_eq!(out.haptics, vec![SwipeHaptic::Generic]);
        let out = o.on_swipe(
            &swipe(SwipePhase::Changed, 90.0, 160.0),
            600.0,
            |_| items(4),
            later,
        );
        assert_eq!(out.haptics, vec![SwipeHaptic::Alignment]);
        assert_eq!(o.shown().unwrap().selected, 2);
        let out = o.on_swipe(
            &swipe(SwipePhase::Ended, 90.0, 160.0),
            600.0,
            |_| items(4),
            later,
        );
        assert_eq!(out.commit, Some((TabId::new("t"), SwipeCommit::Offset(-3))));
        assert_eq!(out.list_open, Some(false));
    }

    #[test]
    fn backing_off_folds_the_list() {
        let now = Instant::now();
        let mut o = SwipeOverlay::default();
        step(&mut o, SwipePhase::Began, 5.0, 4, now);
        step(&mut o, SwipePhase::Changed, 90.0, 4, now);
        o.tick(now + LIST_IDLE);
        let out = o.on_swipe(
            &swipe(SwipePhase::Changed, 40.0, 0.0),
            600.0,
            |_| items(4),
            now + LIST_IDLE,
        );
        assert_eq!(out.list_open, Some(false));
        assert!(!o.list_open());
    }

    fn held_list(now: Instant) -> SwipeOverlay {
        let mut o = SwipeOverlay::default();
        step(&mut o, SwipePhase::Began, 5.0, 4, now);
        step(&mut o, SwipePhase::Changed, 90.0, 4, now);
        assert_eq!(o.tick(now + LIST_IDLE).list_open, Some(true));
        o
    }

    #[test]
    fn abandoning_a_held_list_dismisses_it_and_ends_the_gesture() {
        let now = Instant::now();
        let host = crate::mock::MockUiHost::fresh();
        let window = WindowId::new("w");
        let mut o = held_list(now);
        assert!(o.abandon(host.as_ref(), &window, now));
        assert!(!o.list_open() && !o.engaged());
        assert_eq!(host.swipe_list_notes(&window), vec![SwipeList::Abandoned]);
        assert!(
            o.shown().is_some(),
            "the list fades out instead of vanishing"
        );
        o.tick(now + Duration::from_millis(400));
        assert!(o.shown().is_none());
        assert!(!o.abandon(host.as_ref(), &window, now));
        assert_eq!(host.swipe_list_notes(&window).len(), 1);
    }

    #[test]
    fn a_swipe_that_already_ended_reports_no_open_list_while_it_fades() {
        let now = Instant::now();
        let mut o = held_list(now);
        let out = step(&mut o, SwipePhase::Cancelled, 90.0, 4, now);
        assert_eq!(out.list_open, Some(false));
        assert!(!o.list_open());
        assert!(o.shown().is_some_and(|s| s.list.is_some()));
        let out = step(&mut o, SwipePhase::Began, 5.0, 4, now);
        assert_eq!(out.list_open, None);
    }

    #[test]
    fn a_held_list_is_outlived_by_a_tab_or_profile_change_but_not_a_redraw() {
        let now = Instant::now();
        let host = crate::mock::MockUiHost::fresh();
        let window = host
            .open_window(
                ardia_state::windows::WindowKind::Main,
                Some("https://a.example/"),
            )
            .expect("a window");
        let before = host.store().snapshot();
        let tab = before
            .active_tab(window.as_str())
            .map(|t| t.id.clone())
            .expect("a tab");
        let mut o = SwipeOverlay::default();
        o.on_swipe(
            &PageSwipe {
                tab,
                ..swipe(SwipePhase::Began, 5.0, 0.0)
            },
            600.0,
            |_| items(4),
            now,
        );
        assert!(!o.outlived_by(&before, &before, &window));
        let store = host.store();
        store
            .dispatch(ardia_state::Action::NewTab {
                window: window.clone(),
                tab: ardia_state::NewTab {
                    url: Some("https://b.example/".into()),
                    ..ardia_state::NewTab::default()
                },
            })
            .expect("a new tab");
        let after = store.snapshot();
        assert!(o.outlived_by(&before, &after, &window));
        assert!(swipe_context_changed(&before, &after, &window, None));
        store
            .dispatch(ardia_state::Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .expect("a profile");
        let created = store.snapshot();
        let work = created
            .profile_order
            .iter()
            .find(|p| {
                created
                    .window(window.as_str())
                    .is_some_and(|w| &w.profile_id != *p)
            })
            .cloned()
            .expect("a second profile");
        store
            .dispatch(ardia_state::Action::SwitchProfile {
                window: window.clone(),
                profile: work,
            })
            .expect("switched");
        let switched = store.snapshot();
        assert!(swipe_context_changed(&created, &switched, &window, None));
        let gone = TabId::new("gone");
        assert!(swipe_context_changed(
            &before,
            &before,
            &window,
            Some(&gone)
        ));
        o.dismiss(Duration::ZERO, &mut SwipeEffects::default(), now);
        assert!(!o.outlived_by(&before, &after, &window));
    }

    #[test]
    fn a_discrete_swipe_commits_at_once() {
        let now = Instant::now();
        let mut o = SwipeOverlay::default();
        let out = step(&mut o, SwipePhase::Swipe, 0.0, 2, now);
        assert_eq!(
            out.commit,
            Some((TabId::new("t"), SwipeCommit::Step(HistoryDirection::Back)))
        );
        assert!(o.animating(now));
    }

    const FRAME: Duration = Duration::from_micros(16_667);
    const PANE_W: f32 = 800.0;

    fn frame_at(start: Instant, frame: u32) -> Instant {
        start + FRAME * frame
    }

    fn lefts(o: &SwipeOverlay, now: Instant) -> Vec<(f32, f32)> {
        o.frames(PANE_W, now)
            .iter()
            .map(|f| (f.left, f.fade))
            .collect()
    }

    #[test]
    fn a_discrete_swipe_slides_the_capsule_in_from_the_edge_without_passing_its_inset() {
        let start = Instant::now();
        let mut o = SwipeOverlay::default();
        step(&mut o, SwipePhase::Swipe, 0.0, 2, start);
        let first = o.frames(PANE_W, start)[0];
        assert!(
            first.left + first.w <= 0.0,
            "the capsule starts off the pane, not at {}",
            first.left
        );
        let mut last = first.left;
        let mut between = 0;
        for n in 1..=8 {
            let now = frame_at(start, n);
            if now >= start + SWIPE_DISMISS_SETTLE {
                break;
            }
            let f = o.frames(PANE_W, now)[0];
            assert!(f.left >= last - 1e-3, "frame {n} moved back");
            assert!(
                f.left <= CAPSULE_INSET + 1e-3,
                "frame {n} overshot to {}",
                f.left
            );
            assert_eq!(f.fade, 1.0);
            if f.left > first.left && f.left < CAPSULE_INSET - 0.5 {
                between += 1;
            }
            last = f.left;
        }
        assert!(between >= 2, "only {between} frames between edge and inset");
        let settled = o.frames(PANE_W, start + SWIPE_DISMISS_SETTLE)[0];
        assert!((settled.left - CAPSULE_INSET).abs() < 1e-3);
    }

    #[test]
    fn reduce_motion_puts_a_discrete_swipe_capsule_straight_at_its_inset() {
        let start = Instant::now();
        crate::sidebar::motion_clock::note_still(true);
        let mut o = SwipeOverlay::default();
        step(&mut o, SwipePhase::Swipe, 0.0, 2, start);
        let first = o.frames(PANE_W, start)[0];
        crate::sidebar::motion_clock::note_still(false);
        assert!((first.left - CAPSULE_INSET).abs() < 1e-3);
    }

    #[test]
    fn a_new_swipe_during_the_fade_lets_the_old_capsule_finish_leaving() {
        let start = Instant::now();
        let mut o = SwipeOverlay::default();
        step(&mut o, SwipePhase::Began, 5.0, 2, start);
        step(&mut o, SwipePhase::Changed, 90.0, 2, start);
        step(&mut o, SwipePhase::Ended, 90.0, 2, start);
        let regrab = frame_at(start, 4);
        let before = lefts(&o, regrab);
        assert_eq!(before.len(), 1);
        let (old_left, old_fade) = before[0];
        assert!(old_fade > 0.0 && old_fade < 1.0);
        step(&mut o, SwipePhase::Began, 2.0, 2, regrab);
        let after = lefts(&o, regrab);
        assert!(
            after
                .iter()
                .any(|(l, f)| (l - old_left).abs() < 1e-3 && (f - old_fade).abs() < 1e-3),
            "the leaving capsule vanished: {before:?} -> {after:?}"
        );
        let mut fade = old_fade;
        for n in 5..=12 {
            let now = frame_at(start, n);
            step(
                &mut o,
                SwipePhase::Changed,
                2.0 + 3.0 * (n - 4) as f32,
                2,
                now,
            );
            o.tick(now);
            let frames = lefts(&o, now);
            let live = frames.last().copied().unwrap();
            let expected = capsule_offset(swipe_progress(2.0 + 3.0 * (n - 4) as f32), CAPSULE_SIZE);
            assert!(
                (live.0 - expected).abs() < 1e-3,
                "the new capsule lags the finger"
            );
            if let Some((left, f)) = frames.iter().rev().nth(1).copied() {
                assert!((left - old_left).abs() < 1e-3);
                assert!(f <= fade + 1e-4, "the leaving fade went back up");
                fade = f;
            }
        }
        let gone = start + duration::BASE + FRAME;
        o.tick(gone);
        assert_eq!(o.frames(PANE_W, gone).len(), 1);
    }

    #[test]
    fn folding_the_list_lets_its_rows_fade_out_on_the_exit_curve() {
        let start = Instant::now();
        let mut o = SwipeOverlay::default();
        step(&mut o, SwipePhase::Began, 5.0, 4, start);
        step(&mut o, SwipePhase::Changed, 90.0, 4, start);
        o.tick(start + LIST_IDLE);
        let open = start + LIST_IDLE + Duration::from_millis(400);
        let shown = o.frames(PANE_W, open)[0];
        assert_eq!(shown.rows.map(|(rows, _)| rows.len()), Some(4));
        assert_eq!(shown.list, 1.0);
        step(&mut o, SwipePhase::Changed, 40.0, 4, open);
        assert!(!o.list_open());
        let folding = o.frames(PANE_W, open)[0];
        assert_eq!(
            folding.rows.map(|(rows, _)| rows.len()),
            Some(4),
            "the rows dropped in one frame"
        );
        assert!((folding.list - 1.0).abs() < 1e-3);
        let mut last = folding.list;
        let mut fading = 0;
        for n in 1..=20 {
            let now = frame_at(open, n);
            let f = o.frames(PANE_W, now)[0];
            assert!(f.list <= last + 1e-4);
            if f.list > 0.0 {
                assert!(f.rows.is_some(), "rows gone at list {}", f.list);
                fading += 1;
            }
            last = f.list;
        }
        assert!(fading >= 3, "the rows faded over only {fading} frames");
        assert_eq!(last, 0.0);
        let rest = o.frames(PANE_W, frame_at(open, 30))[0];
        assert!(rest.rows.is_none());
    }

    #[test]
    fn history_rows_end_with_the_new_tab_behind() {
        let steps = vec![
            NavigationStep {
                url: "https://a.com/".into(),
                title: "A".into(),
                current: false,
            },
            NavigationStep {
                url: "https://b.com/".into(),
                title: String::new(),
                current: true,
            },
        ];
        let rows = swipe_items(&steps, HistoryDirection::Back, true);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].offset, Some(-1));
        assert_eq!(rows[1].offset, None);
        assert_eq!(
            commit_of(&rows[1]),
            SwipeCommit::Step(HistoryDirection::Back)
        );
        assert!(swipe_items(&steps, HistoryDirection::Forward, true).is_empty());
    }

    #[test]
    fn the_capsule_is_clipped_to_its_pane_like_the_old_tab_pane() {
        let clip = pane_clip(-30.0, 100.0, 72.0, 72.0, 800.0, 600.0).unwrap();
        assert_eq!((clip.x, clip.y, clip.w, clip.h), (0.0, 100.0, 42.0, 72.0));
        let right = pane_clip(760.0, 100.0, 72.0, 72.0, 800.0, 600.0).unwrap();
        assert_eq!(right.w, 40.0);
        assert!(pane_clip(-80.0, 100.0, 72.0, 72.0, 800.0, 600.0).is_none());
        let inside = pane_clip(14.0, 100.0, 82.0, 82.0, 800.0, 600.0).unwrap();
        assert_eq!((inside.x, inside.w), (14.0, 82.0));
    }

    #[test]
    fn the_capsule_keeps_room_for_its_whole_shadow_inside_the_pane() {
        let room = SHADOW_ROOM;
        assert!(room >= 3.0 * SHADOW_BLUR + SHADOW_OFFSET_Y);
        let inside = shadow_clip(100.0, 100.0, 82.0, 82.0, 800.0, 600.0).unwrap();
        assert_eq!(
            (inside.x, inside.y, inside.w, inside.h),
            (
                100.0 - room,
                100.0 - room,
                82.0 + 2.0 * room,
                82.0 + 2.0 * room
            )
        );
        let edge = shadow_clip(14.0, 100.0, 82.0, 82.0, 800.0, 600.0).unwrap();
        assert_eq!(edge.x, 0.0);
        assert_eq!(edge.w, 14.0 + 82.0 + room);
        let off = shadow_clip(-30.0, 100.0, 72.0, 72.0, 800.0, 600.0).unwrap();
        assert_eq!((off.x, off.w), (0.0, 42.0 + room));
        assert!(shadow_clip(-80.0, 100.0, 72.0, 72.0, 800.0, 600.0).is_none());
    }

    #[test]
    fn swipe_uses_tooltip_ink_on_the_shared_control_surface() {
        assert!((confirmed_wash().a - ardia_theme::tokens::SWIPE_CONFIRMED_WASH.a).abs() < 1e-4);
        assert_eq!(SHADOW_BLUR, ardia_theme::tokens::shadow::POPOVER.radius);
        assert_eq!(
            SHADOW_OFFSET_Y,
            ardia_theme::tokens::shadow::POPOVER.offset[1]
        );
    }
}
