use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::model::EffectiveLayout;
use ardia_state::windows::Popover;
use ardia_state::{Action, BrowserState};
use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{AnyElement, Context, Subscription, Task, Window};

use crate::sidebar::edge_peek::{
    EdgeOutcome, EdgePeek, EdgeSource, PointerWatch, ScreenEdge, SidebarEdgeEvent, SidebarEdgeSink,
    SidebarEdgeWatch, edge_event_reveals, edge_watch, edge_watch_width, reveal_band,
};
use crate::window::browser_window::BrowserWindowView;
use crate::window::layout::ChromeLayout;

pub(crate) struct SidebarEdge {
    pub(crate) peek: EdgePeek,
    sent: Option<SidebarEdgeWatch>,
    sink: SidebarEdgeSink,
    timer: Option<Task<()>>,
    full_screen_peek_at: Option<Instant>,
    pub(crate) empty: EmptyWindowPeek,
    _events: Task<()>,
    _activation: Subscription,
}

impl SidebarEdge {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<BrowserWindowView>) -> Self {
        let (sender, mut receiver) = mpsc::unbounded::<SidebarEdgeEvent>();
        let sink: SidebarEdgeSink = Arc::new(move |event| {
            let _ = sender.unbounded_send(event);
        });
        let events = cx.spawn_in(window, async move |view, cx| {
            let mut missed_one = false;
            while let Some(event) = receiver.next().await {
                if !crate::store_link::deliver(&view, cx, &mut missed_one, |view, window, cx| {
                    view.native_sidebar_edge(event, window, cx)
                }) {
                    break;
                }
            }
        });
        let activation = cx.observe_window_activation(window, |view, window, cx| {
            if window.is_window_active() {
                view.sidebar_edge_focus_gained(window, cx);
            } else {
                view.sidebar_edge_focus_lost(window, cx);
            }
        });
        SidebarEdge {
            peek: EdgePeek::default(),
            sent: None,
            sink,
            timer: None,
            full_screen_peek_at: None,
            empty: EmptyWindowPeek::default(),
            _events: events,
            _activation: activation,
        }
    }
}

fn watches_edge(layout: &ChromeLayout) -> bool {
    layout.sidebar.is_none() && layout.strip.is_none() && layout.float_morph <= 0.0
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct EmptyWindowPeek {
    seen: Option<bool>,
    pub(crate) shown: bool,
    asked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EmptyWindowTurn {
    Show,
    Hide,
}

impl EmptyWindowPeek {
    pub(crate) fn sync(&mut self, empty: bool, enabled: bool) -> Option<EmptyWindowTurn> {
        if !enabled {
            self.shown = false;
        }
        if self.seen == Some(empty) {
            return None;
        }
        self.seen = Some(empty);
        if empty && enabled {
            self.shown = true;
            self.asked = true;
            return Some(EmptyWindowTurn::Show);
        }
        self.asked = false;
        let was_shown = std::mem::take(&mut self.shown);
        was_shown.then_some(EmptyWindowTurn::Hide)
    }

    fn ask_again(&mut self) {
        self.shown = true;
        self.asked = true;
    }

    pub(crate) fn by_hand(&mut self) {
        self.asked = false;
    }

    fn opened(&mut self) {
        if std::mem::take(&mut self.asked) {
            ardia_telemetry::counts::count("sidebar_empty_window_peeks");
        }
    }
}

pub(crate) fn shows_empty_window(state: &BrowserState, window: &str) -> bool {
    let active = state.active_tab(window);
    if active.is_some_and(|tab| !tab.url.is_empty()) {
        return false;
    }
    let active = active.map(|tab| &tab.id);
    state
        .view_tabs(window, None)
        .iter()
        .all(|tab| Some(&tab.id) == active || tab.url.is_empty() || tab.page.is_asleep())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PeekHolders {
    pub menu: bool,
    pub rename: bool,
    pub icon_picker: bool,
    pub resize: bool,
    pub downloads: bool,
    pub popover: bool,
    pub history_menu: bool,
}

impl PeekHolders {
    pub(crate) fn hold(self) -> bool {
        self.menu
            || self.rename
            || self.icon_picker
            || self.resize
            || self.downloads
            || self.popover
            || self.history_menu
    }
}

impl BrowserWindowView {
    fn sidebar_edge_enabled(&self) -> bool {
        let held = self
            .visible_tabs()
            .iter()
            .any(|tab| self.host.page_holds_pointer(&tab.id));
        crate::sidebar::edge_peek::edge_reveal_allowed(
            self.layout.as_ref().is_some_and(watches_edge),
            self.has_sidebar(),
            held,
        )
    }

    fn app_in_front(&self) -> bool {
        crate::window::keeps_key_look() || self.host.app_active()
    }

    pub(crate) fn peek_holders(&self) -> PeekHolders {
        let id = self.window_id.as_str();
        let chrome = self.state.window(id).map(|w| &w.chrome);
        let popover = chrome.and_then(|c| c.popover.as_ref());
        let field_in_sidebar = self.state.effective_layout(id) == EffectiveLayout::ArcSidebar;
        PeekHolders {
            menu: self.ui.menu.is_some(),
            rename: self.ui.rename.is_some(),
            icon_picker: crate::sidebar::icon_picker::is_open(id),
            resize: self.ui.sidebar_drag.is_some(),
            downloads: chrome.is_some_and(|c| c.downloads_open)
                || matches!(popover, Some(Popover::Downloads)),
            popover: field_in_sidebar
                && popover.is_some_and(|p| !matches!(p, Popover::Downloads | Popover::History)),
            history_menu: field_in_sidebar
                && (matches!(popover, Some(Popover::History)) || self.overlays.history_open()),
        }
    }

    fn sidebar_peek_held(&self, window: &Window) -> bool {
        self.sidebar_edge.peek.pointer_at_edge()
            || self.ui.peek_hover
            || self.sidebar_edge.empty.shown
            || (self.panel.is_open() && self.panel.variant == crate::omnibox::Variant::Dropdown)
            || crate::sidebar::hover_card::pointer_on_card(
                self.window_id.as_str(),
                window.mouse_position(),
            )
            || self.peek_holders().hold()
    }

    fn empty_window_peek_enabled(&self) -> bool {
        self.layout.as_ref().is_some_and(watches_edge)
            && self.has_sidebar()
            && self.state.fullscreen_tab(self.window_id.as_str()).is_none()
            && !self.dock.running(crate::sidebar::motion_clock::now())
    }

    fn sync_empty_window_peek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let empty = shows_empty_window(&self.state, self.window_id.as_str());
        let enabled = self.empty_window_peek_enabled();
        let Some(turn) = self.sidebar_edge.empty.sync(empty, enabled) else {
            return;
        };
        cx.defer_in(window, move |view, window, cx| match turn {
            EmptyWindowTurn::Show => view.show_for_empty_window(window, cx),
            EmptyWindowTurn::Hide => {
                let at = view
                    .sidebar_edge
                    .peek
                    .gate
                    .hide(crate::sidebar::motion_clock::now(), false);
                view.schedule_sidebar_close(at, window, cx);
            }
        });
    }

    fn show_for_empty_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let front = self.app_in_front();
        if self.sidebar_edge.peek.gate.show(true, front) {
            self.update_peek(window, cx);
        }
    }

    pub(crate) fn sidebar_edge_strip(
        &mut self,
        over: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ui.edge = over;
        if over {
            self.sidebar_edge.empty.by_hand();
        }
        let (enabled, front) = (self.sidebar_edge_enabled(), self.app_in_front());
        let outcome =
            self.sidebar_edge
                .peek
                .strip(over, enabled, front, crate::sidebar::motion_clock::now());
        self.apply_sidebar_edge(outcome, window, cx);
    }

    pub(crate) fn sidebar_edge_left_outer_edge(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ui.edge = false;
        let outcome = self
            .sidebar_edge
            .peek
            .left_past_outer_edge(crate::sidebar::motion_clock::now());
        self.apply_sidebar_edge(outcome, window, cx);
    }

    pub(crate) fn sidebar_peek_hover(
        &mut self,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ui.peek_hover = hovered;
        let held = self.sidebar_peek_held(window);
        let at =
            self.sidebar_edge
                .peek
                .gate
                .recheck(crate::sidebar::motion_clock::now(), held, true);
        self.schedule_sidebar_close(at, window, cx);
    }

    fn native_sidebar_edge(
        &mut self,
        event: SidebarEdgeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(layout) = self.layout else {
            return;
        };
        if !self.sidebar_edge_enabled() {
            return;
        }
        match event.screen_edge {
            Some(ScreenEdge::Crossed) => {
                ardia_telemetry::counts::count("sidebar_screen_edge_crossings")
            }
            Some(ScreenEdge::Returned) => {
                ardia_telemetry::counts::count("sidebar_screen_edge_returns")
            }
            None => {}
        }
        let scale = crate::scale::current();
        let x = event.point[0] / scale;
        let dragging = crate::sidebar::drag::live_drag(self.window_id.as_str()).is_some();
        let reveals = edge_event_reveals(
            self.sidebar_edge.peek.gate.is_out(),
            x,
            layout.trailing,
            layout.width,
            reveal_band(dragging),
        );
        let front = self.app_in_front();
        let Some(outcome) = self.sidebar_edge.peek.native(
            event,
            reveals,
            true,
            front,
            crate::sidebar::motion_clock::now(),
        ) else {
            return;
        };
        if event.over {
            self.sidebar_edge.empty.by_hand();
        }
        if outcome.crossed {
            self.ui.edge = false;
            self.ui.url_hover = false;
            self.ui.url_buttons_hover = false;
        }
        self.apply_sidebar_edge(outcome, window, cx);
    }

    fn sidebar_edge_focus_gained(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar_edge.empty.shown && !self.sidebar_edge.peek.gate.is_out() {
            self.sidebar_edge.empty.ask_again();
            self.show_for_empty_window(window, cx);
            return;
        }
        let enabled = self.sidebar_edge_enabled();
        if self.sidebar_edge.peek.gate.focus_gained(enabled) {
            self.update_peek(window, cx);
        }
    }

    fn sidebar_edge_focus_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self
            .sidebar_edge
            .peek
            .focus_lost(crate::sidebar::motion_clock::now());
        self.schedule_sidebar_close(at, window, cx);
    }

    fn apply_sidebar_edge(
        &mut self,
        outcome: EdgeOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.schedule_sidebar_close(outcome.hide_at, window, cx);
        if outcome.opened || outcome.closed {
            self.update_peek(window, cx);
        }
    }

    fn schedule_sidebar_close(
        &mut self,
        at: Option<Instant>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_edge.peek.gate.hide_at().is_none() {
            self.sidebar_edge.timer = None;
        }
        let Some(at) = at else {
            return;
        };
        let wait = at.saturating_duration_since(crate::sidebar::motion_clock::now());
        if wait.is_zero() {
            self.sidebar_edge.timer = None;
            self.sidebar_close_due(window, cx);
            return;
        }
        self.sidebar_edge.timer = Some(cx.spawn_in(window, async move |view, cx| {
            crate::sidebar::motion_clock::sleep_until(cx.background_executor().clone(), at).await;
            let _ = view.update_in(cx, |view, window, cx| view.sidebar_close_due(window, cx));
        }));
    }

    fn sidebar_close_due(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let held = self.sidebar_peek_held(window);
        self.sidebar_edge.timer = None;
        if self
            .sidebar_edge
            .peek
            .due(crate::sidebar::motion_clock::now(), held)
        {
            self.ui.url_hover = false;
            self.ui.url_buttons_hover = false;
            self.update_peek(window, cx);
        }
    }

    pub(crate) fn dismiss_full_screen_peek(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let page_full_screen = self.state.fullscreen_tab(self.window_id.as_str()).is_some();
        if !page_full_screen || !self.sidebar_edge.peek.gate.is_out() {
            return false;
        }
        self.sidebar_edge.timer = None;
        self.sidebar_edge.peek.disable();
        self.ui.url_hover = false;
        self.ui.url_buttons_hover = false;
        ardia_telemetry::counts::count("sidebar_full_screen_peek_dismissals");
        self.update_peek(window, cx);
        true
    }

    pub(crate) fn sidebar_dock_changed(&mut self, shown: bool) {
        self.sidebar_edge.timer = None;
        if shown {
            self.sidebar_edge.peek.docked();
        } else {
            self.sidebar_edge.peek.undocked();
        }
        self.ui.edge = false;
        self.ui.peek_hover = false;
    }

    pub(crate) fn sync_sidebar_edge(
        &mut self,
        layout: &ChromeLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.sync_empty_window_peek(window, cx);
        if !(watches_edge(layout) && self.has_sidebar()) {
            if self.sidebar_edge.sent.take().is_some() {
                self.host
                    .watch_sidebar_edge(window, self.window_id.clone(), None);
            }
            let waiting = self.sidebar_edge.peek.gate.waiting_for_focus();
            if self.sidebar_edge.peek.disable() || waiting {
                self.sidebar_edge.timer = None;
                cx.defer_in(window, |view, window, cx| view.update_peek(window, cx));
            }
            return None;
        }
        let dragging = crate::sidebar::drag::live_drag(self.window_id.as_str()).is_some();
        let holding = self.sidebar_edge.peek.gate.is_out();
        let hold_width = layout.frame.peek_hold_width(layout.sidebar_width);
        let native = SidebarEdgeWatch {
            hold: edge_watch_width(holding, dragging, hold_width, layout.frame.inset)
                * crate::scale::current(),
            trailing: layout.trailing,
            while_pressed: holding || dragging,
        };
        let fresh = self.sidebar_edge.sent.is_none();
        if self.sidebar_edge.sent != Some(native) {
            self.sidebar_edge.sent = Some(native);
            self.host.watch_sidebar_edge(
                window,
                self.window_id.clone(),
                Some((native, Arc::clone(&self.sidebar_edge.sink))),
            );
        }
        let on_screen = self.peek.value(crate::sidebar::motion_clock::now()) > 0.0;
        self.sidebar_edge.peek.note_drawn(on_screen);
        let pointer = PointerWatch {
            holding,
            band: reveal_band(dragging),
            hold_width,
            trailing: layout.trailing,
            width: layout.width,
            height: layout.height,
        };
        if fresh {
            let (x, y) = crate::scale::logical_point(window.mouse_position());
            let over = window.is_window_hovered() && pointer.over(x, y);
            let edge = &mut self.sidebar_edge.peek;
            edge.strip_over = over;
            edge.arm = edge.arm.seen(EdgeSource::Strip, over);
        }
        let held = self.sidebar_peek_held(window);
        if let Some(at) =
            self.sidebar_edge
                .peek
                .gate
                .recheck(crate::sidebar::motion_clock::now(), held, false)
        {
            self.schedule_sidebar_close(Some(at), window, cx);
        }
        let over_page = if layout.frame.inset < pointer.band && self.sidebar_edge_enabled() {
            ardia_state::platform::PlatformProfile::for_os(
                crate::window::caption_buttons::platform(),
            )
            .input
            .edge_strip_over_pages
        } else {
            ardia_state::platform::EdgeStripOverPages::LeftToPage
        };
        Some(edge_watch(
            &self.emit,
            pointer,
            self.sidebar_edge.peek.strip_over,
            !self.sidebar_edge.peek.arm.armed || self.sidebar_edge.peek.dwelling(),
            over_page,
        ))
    }

    pub(crate) fn update_peek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.sidebar_edge.peek.gate.is_out()
            && self.sidebar_edge_enabled()
            && self.has_sidebar();
        let now = crate::sidebar::motion_clock::now();
        if wanted != (self.peek.target() > 0.5) {
            if !wanted {
                crate::sidebar::hover_card::interrupt(self.window_id.as_str(), window, cx);
                crate::sidebar::strip_hover::interrupt(self.window_id.as_str(), window);
                crate::sidebar::row_look::clear_hovered(self.window_id.as_str());
            }
            let reduce = self.reduce_motion(cx);
            let (duration, curve) = crate::window::motion::PEEK_MOVE;
            if !reduce {
                crate::window::motion::begin_chrome_motion(window);
            }
            if wanted {
                if !reduce && cx.power_mode() == gpui::PowerMode::LowPower {
                    ardia_telemetry::counts::count("sidebar_peeks_low_power");
                }
                if !reduce && !window.is_window_active() {
                    ardia_telemetry::counts::count("sidebar_peeks_inactive_window");
                }
                self.sidebar_edge.empty.opened();
                crate::window::hover_hold::note_peek_arrived(self.window_id.as_str(), now);
                note_sidebar_peek(
                    self.peek.value(now) > 0.0,
                    self.state.settings.auto_hide_tabs,
                    self.look.treatment.custom.is_some(),
                );
            }
            self.peek.go(
                if wanted { 1.0 } else { 0.0 },
                if reduce { Duration::ZERO } else { duration },
                curve,
                now,
            );
            self.note_peek_turned(wanted, window, now);
            self.host.dispatch(Action::SetSidebarPeeking {
                window: self.window_id.clone(),
                peeking: wanted,
            });
        }
        cx.notify();
    }

    fn note_peek_turned(&mut self, shown: bool, window: &Window, now: Instant) {
        use ardia_telemetry::counts::count;
        if shown {
            if self.state.fullscreen_tab(self.window_id.as_str()).is_some() {
                count("sidebar_page_full_screen_peeks");
            }
            if self.layout.is_some_and(|l| l.frame.inset < 4.0) {
                count("sidebar_thin_frame_peeks");
            }
            let full_screen = self.window_full_screen(window);
            if full_screen {
                count("sidebar_full_screen_peeks");
            }
            self.sidebar_edge.full_screen_peek_at = full_screen.then_some(now);
            return;
        }
        if self.ui.sidebar_drag.is_some() {
            count("sidebar_peek_closes_while_resizing");
        }
        if let Some(at) = self.sidebar_edge.full_screen_peek_at.take()
            && now.saturating_duration_since(at) < Duration::from_millis(500)
        {
            count("sidebar_full_screen_peek_quick_closes");
        }
    }
}

fn note_sidebar_peek(bounce: bool, auto_hide_tabs: bool, theme_colours: bool) {
    ardia_telemetry::counts::count("sidebar_peeks");
    if theme_colours {
        ardia_telemetry::counts::count("hover_sidebar_theme_colours");
    }
    if bounce {
        ardia_telemetry::counts::count("sidebar_peek_bounces");
    }
    if !auto_hide_tabs {
        ardia_telemetry::counts::count("tab_peeks_with_auto_hide_off");
    }
}
