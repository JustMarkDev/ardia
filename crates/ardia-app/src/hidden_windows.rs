pub(crate) mod admission;

mod reservation;
pub use admission::Purpose;
use std::collections::{HashMap, HashSet};
use std::sync::Weak;
use std::time::{Duration, Instant};

use ardia_engine::{BrowserEngine, EngineProfileId, EngineTabId, EngineWindowId};

use crate::coordinator::AppCoordinator;

pub const FIRST_RETRY: Duration = Duration::from_secs(1);
pub const LONGEST_RETRY: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Reserved(u32),
    Idle,
    Closing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    CloseTabs(Vec<EngineTabId>),
    CloseWindow(EngineWindowId),
}

#[derive(Clone, Debug)]
pub struct Hidden {
    pub profile: EngineProfileId,
    pub purpose: Purpose,
    pub state: State,
    pub tabs: HashSet<EngineTabId>,
    next_check: Option<Instant>,
    wait: Duration,
    asked_window: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    Closed,
    Moved,
    Unconfirmed(EngineTabId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabOut {
    pub left: Left,
    pub asked: bool,
    pub purpose: Purpose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gone {
    pub profile: EngineProfileId,
    pub purpose: Purpose,
    pub asked: bool,
    pub last_of_profile: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Due {
    Ask,
    Wait,
}

#[derive(Default)]
pub struct HiddenWindows {
    creating: Option<EngineProfileId>,
    windows: HashMap<EngineWindowId, Hidden>,
    asked: HashSet<(EngineWindowId, EngineTabId)>,
    will_close: HashSet<(EngineWindowId, EngineTabId)>,
    pending_departures: Vec<crate::counted::Counted<TabOut>>,
    next_confirmation: Option<Instant>,
    cleanup_wanted: bool,
    idle_checked: Option<Instant>,
    armed: Option<(Instant, u64)>,
    generation: u64,
    timers_off: bool,
}

impl HiddenWindows {
    pub fn get(&self, window: EngineWindowId) -> Option<&Hidden> {
        self.windows.get(&window)
    }

    pub fn state(&self, window: EngineWindowId) -> Option<State> {
        self.windows.get(&window).map(|hidden| hidden.state)
    }

    pub fn usable(&self, profile: EngineProfileId, purpose: Purpose) -> Option<EngineWindowId> {
        self.windows
            .iter()
            .filter(|(_, hidden)| {
                admission::usable(
                    (hidden.profile, hidden.purpose),
                    (profile, purpose),
                    hidden.state == State::Closing,
                )
            })
            .map(|(window, _)| *window)
            .min_by_key(|window| window.get())
    }

    pub fn add(&mut self, window: EngineWindowId, profile: EngineProfileId, purpose: Purpose) {
        self.windows.entry(window).or_insert(Hidden {
            profile,
            purpose,
            state: State::Idle,
            tabs: HashSet::new(),
            next_check: None,
            wait: FIRST_RETRY,
            asked_window: false,
        });
    }

    pub fn reserve(&mut self, window: EngineWindowId) -> bool {
        let Some(hidden) = self.windows.get_mut(&window) else {
            return false;
        };
        hidden.state = match hidden.state {
            State::Idle => {
                hidden.next_check = None;
                State::Reserved(1)
            }
            State::Reserved(held) => State::Reserved(held + 1),
            State::Closing => return false,
        };
        true
    }

    pub fn unreserve(&mut self, window: EngineWindowId) -> Option<Purpose> {
        let hidden = self.windows.get_mut(&window)?;
        let State::Reserved(held) = hidden.state else {
            return None;
        };
        if held > 1 {
            hidden.state = State::Reserved(held - 1);
            return None;
        }
        hidden.state = State::Idle;
        Some(hidden.purpose)
    }

    pub fn idle_and_empty(&self, window: EngineWindowId) -> bool {
        self.windows
            .get(&window)
            .is_some_and(|hidden| hidden.state == State::Idle && hidden.tabs.is_empty())
    }

    pub fn tab_in(&mut self, window: EngineWindowId, tab: EngineTabId) -> bool {
        let Some(hidden) = self.windows.get_mut(&window) else {
            return false;
        };
        hidden.tabs.insert(tab);
        true
    }

    pub fn tab_will_close(&mut self, tab: EngineTabId) {
        self.will_close.extend(
            self.windows
                .iter()
                .filter(|(_, hidden)| hidden.tabs.contains(&tab))
                .map(|(window, _)| (*window, tab)),
        );
    }

    pub fn tab_out(&mut self, window: EngineWindowId, tab: EngineTabId) -> Option<TabOut> {
        let hidden = self.windows.get_mut(&window)?;
        if !hidden.tabs.remove(&tab) {
            return None;
        }
        let purpose = hidden.purpose;
        Some(self.left(window, tab, purpose))
    }

    fn left(&mut self, window: EngineWindowId, tab: EngineTabId, purpose: Purpose) -> TabOut {
        let closed = self.will_close.remove(&(window, tab));
        let asked = self.asked.remove(&(window, tab));
        TabOut {
            left: if closed {
                Left::Closed
            } else {
                Left::Unconfirmed(tab)
            },
            asked,
            purpose,
        }
    }

    pub fn settle(&mut self, window: EngineWindowId, tabs: &[EngineTabId]) -> Vec<TabOut> {
        let Some(hidden) = self.windows.get_mut(&window) else {
            return Vec::new();
        };
        let listed: HashSet<EngineTabId> = tabs.iter().copied().collect();
        let mut gone: Vec<EngineTabId> = hidden.tabs.difference(&listed).copied().collect();
        gone.sort_by_key(|tab| tab.get());
        let purpose = hidden.purpose;
        hidden.tabs = listed;
        if hidden.state == State::Idle {
            hidden.next_check = None;
        }
        gone.into_iter()
            .map(|tab| self.left(window, tab, purpose))
            .collect()
    }

    pub fn close(&mut self, window: EngineWindowId, now: Instant) -> bool {
        let Some(hidden) = self.windows.get_mut(&window) else {
            return false;
        };
        match hidden.state {
            State::Reserved(_) => false,
            State::Closing => true,
            State::Idle => {
                hidden.state = State::Closing;
                hidden.wait = FIRST_RETRY;
                hidden.asked_window = false;
                hidden.next_check = Some(now);
                true
            }
        }
    }

    pub fn wake(&mut self, window: EngineWindowId, now: Instant) {
        if let Some(hidden) = self.windows.get_mut(&window)
            && hidden.state == State::Closing
        {
            hidden.next_check = Some(now);
        }
    }

    pub fn wake_all(&mut self, now: Instant) {
        let closing: Vec<EngineWindowId> = self.windows_in(State::Closing);
        for window in closing {
            self.wake(window, now);
        }
    }

    pub fn due(&self, window: EngineWindowId, now: Instant) -> Option<Due> {
        let hidden = self.windows.get(&window)?;
        if hidden.state != State::Closing {
            return None;
        }
        Some(if hidden.next_check.is_none_or(|at| at <= now) {
            Due::Ask
        } else {
            Due::Wait
        })
    }

    pub fn due_windows(&self, now: Instant) -> Vec<EngineWindowId> {
        let mut due: Vec<_> = self
            .windows
            .iter()
            .filter(|(_, hidden)| hidden.next_check.is_some_and(|at| at <= now))
            .map(|(window, _)| *window)
            .collect();
        due.sort_by_key(|window| window.get());
        due
    }

    pub fn defer(&mut self, window: EngineWindowId, now: Instant) {
        if let Some(hidden) = self.windows.get_mut(&window)
            && !matches!(hidden.state, State::Reserved(_))
        {
            hidden.next_check = Some(now + hidden.wait);
        }
    }

    pub fn ask(&mut self, window: EngineWindowId, now: Instant) -> Option<Ask> {
        let hidden = self.windows.get_mut(&window)?;
        if hidden.state != State::Closing {
            return None;
        }
        hidden.next_check = Some(now + hidden.wait);
        hidden.wait = (hidden.wait * 2).min(LONGEST_RETRY);
        if hidden.tabs.is_empty() {
            return Some(Ask::CloseWindow(window));
        }
        let mut tabs: Vec<EngineTabId> = hidden.tabs.iter().copied().collect();
        tabs.sort_by_key(|tab| tab.get());
        Some(Ask::CloseTabs(tabs))
    }

    fn note_tab_ask(&mut self, window: EngineWindowId, tab: EngineTabId) -> bool {
        !self.asked.insert((window, tab))
    }

    fn note_window_ask(&mut self, window: EngineWindowId) -> bool {
        self.windows
            .get_mut(&window)
            .is_some_and(|hidden| std::mem::replace(&mut hidden.asked_window, true))
    }

    pub fn closed(&mut self, window: EngineWindowId) -> Option<Gone> {
        let hidden = self.windows.remove(&window)?;
        self.asked.retain(|(owner, _)| *owner != window);
        self.will_close.retain(|(owner, _)| *owner != window);
        let last_of_profile = !self
            .windows
            .values()
            .any(|other| other.profile == hidden.profile);
        Some(Gone {
            profile: hidden.profile,
            purpose: hidden.purpose,
            asked: hidden.asked_window,
            last_of_profile,
        })
    }

    pub fn next_due(&self) -> Option<Instant> {
        self.windows
            .values()
            .filter_map(|hidden| hidden.next_check)
            .chain(self.next_confirmation)
            .min()
    }

    pub fn profile_busy(&self, profile: EngineProfileId) -> bool {
        self.creating == Some(profile)
            || self
                .windows
                .values()
                .any(|hidden| hidden.profile == profile)
    }

    fn windows_in(&self, state: State) -> Vec<EngineWindowId> {
        let mut found: Vec<EngineWindowId> = self
            .windows
            .iter()
            .filter(|(_, hidden)| hidden.state == state)
            .map(|(window, _)| *window)
            .collect();
        found.sort_by_key(|window| window.get());
        found
    }

    pub fn windows_of(
        &self,
        profile: Option<EngineProfileId>,
        purpose: Option<Purpose>,
    ) -> Vec<EngineWindowId> {
        let mut found: Vec<EngineWindowId> = self
            .windows
            .iter()
            .filter(|(_, hidden)| {
                profile.is_none_or(|profile| hidden.profile == profile)
                    && purpose.is_none_or(|purpose| hidden.purpose == purpose)
            })
            .map(|(window, _)| *window)
            .collect();
        found.sort_by_key(|window| window.get());
        found
    }

    fn arm(&mut self, at: Instant) -> Option<u64> {
        if self.timers_off || self.armed.is_some_and(|(armed, _)| armed <= at) {
            return None;
        }
        self.generation += 1;
        self.armed = Some((at, self.generation));
        Some(self.generation)
    }

    fn fire(&mut self, generation: u64) -> bool {
        if self.armed.is_some_and(|(_, armed)| armed == generation) {
            self.armed = None;
            return true;
        }
        false
    }
}

pub struct HiddenReservation {
    coordinator: Weak<AppCoordinator>,
    pub window: EngineWindowId,
}

impl Drop for HiddenReservation {
    fn drop(&mut self) {
        if let Some(c) = self.coordinator.upgrade() {
            c.hidden_reservation_ended(self.window);
        }
    }
}

fn add(field: &'static str, by: u64) {
    if by == 0 {
        return;
    }
    let consent = ardia_telemetry::counts::consent_in_scope();
    ardia_telemetry::counts::add_for(consent.as_ref(), field, by);
}

fn confirmed(engine: &dyn BrowserEngine, out: TabOut) -> TabOut {
    let Left::Unconfirmed(tab) = out.left else {
        return out;
    };
    let left = match engine.tab_info(tab) {
        Err(problem) if problem.is_gone() => Left::Closed,
        Ok(info) if info.closed => Left::Closed,
        Ok(_) => Left::Moved,
        Err(_) => Left::Unconfirmed(tab),
    };
    TabOut { left, ..out }
}

fn count_tab_out(tab: TabOut) {
    let field = match tab.left {
        Left::Closed if tab.asked => "cli_offscreen_tabs_closed",
        Left::Moved => "cli_offscreen_tabs_moved_out",
        _ => return,
    };
    add(field, 1);
}

impl AppCoordinator {
    pub(crate) fn hidden<R>(&self, run: impl FnOnce(&mut HiddenWindows) -> R) -> R {
        run(&mut self.bridge.lock().hidden)
    }

    pub fn hidden_state(&self, window: EngineWindowId) -> Option<State> {
        self.hidden(|book| book.state(window))
    }

    pub fn set_hidden_timers(&self, on: bool) {
        self.hidden(|book| {
            book.timers_off = !on;
            book.armed = None;
        });
    }

    pub(crate) fn may_close_hidden(&self) -> bool {
        !self.is_shutting_down()
    }

    pub(crate) fn hidden_window_open(&self, window: EngineWindowId) -> bool {
        self.hidden_state(window).is_some()
            && self
                .engine()
                .is_some_and(|engine| engine.window_info(window).is_ok())
    }

    #[cfg(test)]
    pub(crate) fn hidden_window(
        &self,
        profile: EngineProfileId,
        purpose: Purpose,
        create: impl FnOnce() -> Option<EngineWindowId>,
        configure: impl FnOnce(EngineWindowId) -> bool,
    ) -> Option<EngineWindowId> {
        if let Some(window) = self.hidden(|book| book.usable(profile, purpose)) {
            return Some(window);
        }
        let window = create()?;
        self.hidden(|book| book.add(window, profile, purpose));
        if !configure(window) {
            self.close_hidden(window);
            return None;
        }
        Some(window)
    }

    fn hidden_reservation_ended(&self, window: EngineWindowId) {
        let Some(purpose) = self.hidden(|book| book.unreserve(window)) else {
            return;
        };
        let cleaning = purpose == Purpose::Offscreen
            && self.hidden(|book| book.cleanup_wanted)
            && self.feed.control_idle_for().is_some();
        if cleaning {
            self.close_hidden(window);
        } else {
            self.check_hidden(window);
        }
    }

    pub(crate) fn hidden_tab_added(&self, window: EngineWindowId, tab: EngineTabId) {
        self.hidden(|book| book.tab_in(window, tab));
    }

    pub(crate) fn close_hidden(&self, window: EngineWindowId) {
        let now = self.clock_now();
        if self.hidden(|book| book.close(window, now)) {
            self.check_hidden(window);
        }
    }

    pub(crate) fn close_hidden_if_idle_and_empty(&self, window: EngineWindowId) {
        if self.hidden(|book| book.idle_and_empty(window)) {
            self.close_hidden(window);
        }
    }

    pub fn begin_offscreen_cleanup(&self) {
        let now = self.clock_now();
        let closing = self.hidden(|book| {
            book.cleanup_wanted = true;
            book.windows_of(None, Some(Purpose::Offscreen))
                .into_iter()
                .filter(|window| book.close(*window, now))
                .collect::<Vec<EngineWindowId>>()
        });
        for window in closing {
            self.check_hidden(window);
        }
    }

    pub(crate) fn hidden_profile_busy(&self, profile: EngineProfileId) -> bool {
        self.hidden(|book| book.profile_busy(profile))
    }

    pub(crate) fn release_hidden_of_profile(&self, profile: EngineProfileId) {
        for window in self.hidden(|book| book.windows_of(Some(profile), None)) {
            self.close_hidden_if_idle_and_empty(window);
        }
    }

    pub(crate) fn hidden_reconnected(&self) {
        self.hidden(|book| book.cleanup_wanted = false);
    }

    pub(crate) fn hidden_reconcile(&self) {
        let now = self.clock_now();
        let owned = self.hidden(|book| {
            book.wake_all(now);
            book.windows_of(None, None)
        });
        for window in owned {
            self.check_hidden(window);
        }
        self.arm_hidden_timer();
    }

    pub(crate) fn hidden_wake(&self) {
        let now = self.clock_now();
        self.hidden(|book| book.wake_all(now));
        self.tick_hidden_windows_at(now);
    }

    pub fn tick_hidden_windows_at(&self, now: Instant) {
        self.offscreen_idle_check(now);
        let departures = self.hidden(|book| {
            if book.next_confirmation.is_some_and(|at| at <= now) {
                book.next_confirmation = None;
                std::mem::take(&mut book.pending_departures)
            } else {
                Vec::new()
            }
        });
        self.retry_departures(departures, now);
        for window in self.hidden(|book| book.due_windows(now)) {
            self.check_hidden_at(window, now);
        }
        self.arm_hidden_timer();
    }

    fn check_hidden(&self, window: EngineWindowId) {
        self.check_hidden_at(window, self.clock_now());
        self.arm_hidden_timer();
    }

    fn check_hidden_at(&self, window: EngineWindowId, now: Instant) {
        let Some((profile, purpose)) = self.hidden(|book| {
            book.get(window)
                .map(|hidden| (hidden.profile, hidden.purpose))
        }) else {
            return;
        };
        let Some(engine) = self.engine() else {
            return;
        };
        match engine.window_info(window) {
            Err(problem) if problem.is_gone() => return self.hidden_window_gone(window),
            Err(_) => return self.hidden(|book| book.defer(window, now)),
            Ok(_) => {}
        }
        let tabs = match engine.tabs_for_profile(window, profile) {
            Ok(tabs) => tabs,
            Err(_) if crate::reconcile::engine_profile_gone(engine.as_ref(), profile) => Vec::new(),
            Err(_) => return self.hidden(|book| book.defer(window, now)),
        };
        let departures = self.hidden(|book| book.settle(window, &tabs));
        self.confirm_departures(departures, now);
        if self.hidden(|book| book.idle_and_empty(window)) {
            self.hidden(|book| book.close(window, now));
        }
        if self.hidden(|book| book.due(window, now)) != Some(Due::Ask) {
            return;
        }
        let attached = purpose == Purpose::Offscreen && self.feed.control_idle_for().is_none();
        if !self.may_close_hidden() || (attached && !tabs.is_empty()) {
            return self.hidden(|book| book.defer(window, now));
        }
        let Some(ask) = self.hidden(|book| book.ask(window, now)) else {
            return;
        };
        match ask {
            Ask::CloseTabs(tabs) => {
                for tab in tabs {
                    if self.may_close_hidden()
                        && (purpose != Purpose::Offscreen || self.feed.control_idle_for().is_some())
                        && engine
                            .tabs_for_profile(window, profile)
                            .is_ok_and(|current| current.contains(&tab))
                    {
                        let again = self.hidden(|book| book.note_tab_ask(window, tab));
                        if again && purpose == Purpose::Offscreen {
                            add("cli_offscreen_close_reasks", 1);
                        }
                        let _ = engine.close(tab);
                    }
                }
            }
            Ask::CloseWindow(window) => {
                let again = self.hidden(|book| book.note_window_ask(window));
                if again && purpose == Purpose::Offscreen {
                    add("cli_offscreen_close_reasks", 1);
                }
                let _ = engine.close_window(window);
            }
        }
    }

    pub(crate) fn hidden_tab_inserted(&self, window: EngineWindowId, tab: EngineTabId) {
        let now = self.clock_now();
        let closing = self.hidden(|book| {
            let ours = book.tab_in(window, tab) && book.state(window) == Some(State::Closing);
            if ours {
                book.wake(window, now);
            }
            ours
        });
        if closing {
            self.check_hidden(window);
        }
    }

    pub(crate) fn hidden_tab_will_close(&self, tab: EngineTabId) {
        self.hidden(|book| book.tab_will_close(tab));
    }

    pub(crate) fn hidden_tab_removed(&self, window: EngineWindowId, tab: EngineTabId) {
        let now = self.clock_now();
        let Some(out) = self.hidden(|book| {
            let out = book.tab_out(window, tab)?;
            book.wake(window, now);
            Some(out)
        }) else {
            return;
        };
        self.confirm_departures([out], now);
        self.check_hidden(window);
    }

    fn confirm_departures(&self, tabs: impl IntoIterator<Item = TabOut>, now: Instant) {
        self.retry_departures(
            tabs.into_iter()
                .filter(|tab| tab.purpose == Purpose::Offscreen)
                .map(crate::counted::Counted::new),
            now,
        );
    }

    fn retry_departures(
        &self,
        departures: impl IntoIterator<Item = crate::counted::Counted<TabOut>>,
        now: Instant,
    ) {
        let engine = self.engine();
        let mut pending = Vec::new();
        for mut departure in departures {
            if let Some(engine) = &engine {
                *departure.get_mut() = confirmed(engine.as_ref(), *departure.get());
            }
            if matches!(departure.get().left, Left::Unconfirmed(_)) {
                pending.push(departure);
            } else {
                departure.run(count_tab_out);
            }
        }
        if !pending.is_empty() {
            self.hidden(|book| {
                book.pending_departures.extend(pending);
                book.next_confirmation.get_or_insert(now + LONGEST_RETRY);
            });
        }
    }

    pub(crate) fn hidden_window_closed(&self, window: EngineWindowId) {
        let now = self.clock_now();
        if self.hidden(|book| {
            book.wake(window, now);
            book.get(window).is_some()
        }) {
            self.check_hidden(window);
        }
    }

    fn hidden_window_gone(&self, window: EngineWindowId) {
        let Some((departures, gone)) = self.hidden(|book| {
            let departures = book.settle(window, &[]);
            Some((departures, book.closed(window)?))
        }) else {
            return;
        };
        self.confirm_departures(departures, self.clock_now());
        match gone.purpose {
            Purpose::Offscreen if gone.asked => add("cli_offscreen_windows_released", 1),
            Purpose::Blocker if gone.asked => add("content_blocker_windows_closed", 1),
            _ => {}
        }
        if gone.last_of_profile && !self.is_shutting_down() {
            self.post(|coordinator| {
                coordinator.release_unused_profiles(&coordinator.store().snapshot());
            });
        }
    }

    fn offscreen_idle_deadline(&self) -> Option<Instant> {
        if !crate::control_ops::offscreen::served(self) || self.hidden(|book| book.cleanup_wanted) {
            return None;
        }
        let since = self.feed.control_idle_since()?;
        if self.hidden(|book| book.idle_checked == Some(since)) {
            return None;
        }
        Some(since + crate::control_ops::offscreen::CLOSE_AFTER)
    }

    fn offscreen_idle_check(&self, now: Instant) {
        let Some(at) = self.offscreen_idle_deadline() else {
            return;
        };
        if at > now {
            return;
        }
        let (Some(engine), Some(since)) = (self.engine(), self.feed.control_idle_since()) else {
            return;
        };
        self.hidden(|book| book.idle_checked = Some(since));
        let status = engine.call_service("ac_cli_control", "", "{}");
        let weak = self.weak();
        crate::request_ticket::under(None, || {
            self.spawn(async move {
                let live = status
                    .await
                    .ok()
                    .and_then(|status| {
                        status
                            .get("connections")
                            .and_then(serde_json::Value::as_u64)
                    })
                    .unwrap_or(0);
                let Some(coordinator) = weak.upgrade() else {
                    return;
                };
                let still_idle = coordinator.feed.control_idle_since() == Some(since);
                if live == 0 && still_idle {
                    crate::control_ops::offscreen::cleanup_began(&coordinator);
                    coordinator.begin_offscreen_cleanup();
                }
            });
        });
    }

    pub(crate) fn arm_hidden_timer(&self) {
        let next = [
            self.hidden(|book| book.next_due()),
            self.offscreen_idle_deadline(),
        ]
        .into_iter()
        .flatten()
        .min();
        let Some(at) = next else {
            return;
        };
        let Some(generation) = self.hidden(|book| book.arm(at)) else {
            return;
        };
        let weak = self.weak();
        let wait = at.saturating_duration_since(self.clock_now());
        let consent = crate::counted::token();
        crate::request_ticket::under(None, || {
            self.spawn_under(consent, async move {
                let _ = crate::control_ops::targets::timer(wait).await;
                if let Some(coordinator) = weak.upgrade()
                    && coordinator.hidden(|book| book.fire(generation))
                {
                    let now = coordinator.clock_now();
                    coordinator.tick_hidden_windows_at(now);
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(raw: u64) -> EngineWindowId {
        EngineWindowId::from_raw(raw).expect("an id")
    }

    fn tab(raw: u64) -> EngineTabId {
        EngineTabId::from_raw(raw).expect("an id")
    }

    fn profile(raw: u64) -> EngineProfileId {
        EngineProfileId::from_raw(raw).expect("an id")
    }

    fn closing_with_tab() -> (HiddenWindows, Instant) {
        let mut book = HiddenWindows::default();
        let now = Instant::now();
        book.add(window(1), profile(1), Purpose::Offscreen);
        book.tab_in(window(1), tab(7));
        assert!(book.close(window(1), now));
        assert_eq!(book.ask(window(1), now), Some(Ask::CloseTabs(vec![tab(7)])));
        assert!(!book.note_tab_ask(window(1), tab(7)));
        (book, now)
    }

    #[test]
    fn a_reserved_window_is_never_closed_and_is_reused_by_the_next_request() {
        let mut book = HiddenWindows::default();
        let now = Instant::now();
        book.add(window(1), profile(1), Purpose::Offscreen);
        assert!(book.reserve(window(1)));
        assert!(!book.close(window(1), now));
        assert_eq!(book.usable(profile(1), Purpose::Offscreen), Some(window(1)));
        assert!(book.reserve(window(1)));
        assert_eq!(book.unreserve(window(1)), None);
        assert_eq!(book.unreserve(window(1)), Some(Purpose::Offscreen));
        assert_eq!(book.state(window(1)), Some(State::Idle));
    }

    #[test]
    fn a_closing_window_asks_its_tabs_then_itself_and_is_gone_only_when_removed() {
        let (mut book, now) = closing_with_tab();
        assert_eq!(book.usable(profile(1), Purpose::Offscreen), None);
        book.tab_will_close(tab(7));
        assert_eq!(
            book.tab_out(window(1), tab(7)),
            Some(TabOut {
                left: Left::Closed,
                asked: true,
                purpose: Purpose::Offscreen
            })
        );
        book.wake(window(1), now);
        assert_eq!(book.ask(window(1), now), Some(Ask::CloseWindow(window(1))));
        assert!(!book.note_window_ask(window(1)));
        assert!(book.profile_busy(profile(1)), "asking isn't closing");
        let gone = book.closed(window(1)).expect("owned");
        assert!(gone.last_of_profile && gone.asked);
        assert!(!book.profile_busy(profile(1)));
    }

    #[test]
    fn a_tab_leaving_another_window_never_leaves_ours_or_spends_its_close_mark() {
        let (mut book, _) = closing_with_tab();
        book.tab_will_close(tab(7));
        assert_eq!(book.tab_out(window(9), tab(7)), None);
        assert!(
            book.get(window(1))
                .is_some_and(|hidden| hidden.tabs.contains(&tab(7)))
        );
        assert_eq!(
            book.tab_out(window(1), tab(7)).map(|out| out.left),
            Some(Left::Closed),
            "the other window's removal left our close mark alone"
        );
    }

    #[test]
    fn a_tab_that_leaves_without_a_close_mark_is_unconfirmed_until_the_engine_answers() {
        let mut book = HiddenWindows::default();
        book.add(window(1), profile(1), Purpose::Offscreen);
        book.tab_in(window(1), tab(7));
        assert_eq!(
            book.tab_out(window(1), tab(7)).map(|out| out.left),
            Some(Left::Unconfirmed(tab(7)))
        );
    }

    #[test]
    fn a_close_that_never_happens_is_asked_again_forever_on_a_growing_wait() {
        let (mut book, start) = closing_with_tab();
        assert!(
            book.due_windows(start).is_empty(),
            "not before the first wait"
        );
        let mut at = start;
        let mut waits = Vec::new();
        for _ in 0..40 {
            let next = book.next_due().expect("still closing");
            waits.push(next - at);
            at = next;
            assert_eq!(book.due_windows(at), vec![window(1)]);
            assert_eq!(book.ask(window(1), at), Some(Ask::CloseTabs(vec![tab(7)])));
        }
        assert_eq!(waits[0], FIRST_RETRY);
        assert_eq!(waits[1], FIRST_RETRY * 2);
        assert_eq!(*waits.last().expect("waits"), LONGEST_RETRY);
        assert!(book.next_due().is_some(), "there is no last try");
    }

    #[test]
    fn a_deferred_window_keeps_its_wait_and_a_wake_never_resets_it() {
        let (mut book, start) = closing_with_tab();
        let at = book.next_due().expect("closing");
        book.ask(window(1), at);
        let wait = book.get(window(1)).expect("owned").wait;
        book.defer(window(1), at);
        book.wake(window(1), at);
        assert_eq!(book.due_windows(at), vec![window(1)]);
        assert_eq!(book.get(window(1)).expect("owned").wait, wait);
        assert!(at > start);
    }

    #[test]
    fn a_listing_settles_the_hints_without_ending_the_window() {
        let (mut book, _) = closing_with_tab();
        let outs = book.settle(window(1), &[tab(8)]);
        assert_eq!(
            outs,
            vec![TabOut {
                left: Left::Unconfirmed(tab(7)),
                asked: true,
                purpose: Purpose::Offscreen
            }]
        );
        assert_eq!(book.state(window(1)), Some(State::Closing));
        assert!(
            book.get(window(1))
                .is_some_and(|hidden| hidden.tabs.contains(&tab(8)))
        );
    }

    #[test]
    fn a_tab_missing_from_a_listing_counts_closed_or_moved_only_as_the_engine_confirms() {
        use ardia_engine::BrowserEngine;
        let world = crate::tab_lifecycle::tests::World::new(1);
        let live = world.app.engine_tab(&world.hidden[0]).expect("a page");
        let unconfirmed = |tab| TabOut {
            left: Left::Unconfirmed(tab),
            asked: true,
            purpose: Purpose::Offscreen,
        };
        assert_eq!(
            confirmed(world.engine.as_ref(), unconfirmed(live)).left,
            Left::Moved,
            "an asked tab still alive elsewhere moved; a close request isn't a close"
        );
        world
            .engine
            .tab_command(live, ardia_engine::TabCommand::CloseNow)
            .expect("the page closes");
        world.pump();
        assert_eq!(
            confirmed(world.engine.as_ref(), unconfirmed(live)).left,
            Left::Closed
        );
        let seen_closing = TabOut {
            left: Left::Closed,
            ..unconfirmed(live)
        };
        assert_eq!(confirmed(world.engine.as_ref(), seen_closing), seen_closing);
    }

    #[test]
    fn a_stale_timer_does_nothing() {
        let mut book = HiddenWindows::default();
        let now = Instant::now();
        let first = book.arm(now + LONGEST_RETRY).expect("armed");
        let second = book.arm(now).expect("an earlier deadline re-arms");
        assert!(!book.fire(first));
        assert!(book.fire(second));
        book.timers_off = true;
        assert_eq!(book.arm(now), None);
    }
}
