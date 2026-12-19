pub use crate::platform::scroll_zoom::*;

#[cfg(any(test, target_os = "macos"))]
pub(crate) mod device_kinds;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use ardia_engine::recent::{Recent, Ring};
use ardia_state::TabId;
use ardia_telemetry::consent::Consent;
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;

pub const ZOOM_STEP_DELTA: f64 = 30.0;
pub const CREDIT_LIFETIME: Duration = Duration::from_millis(500);
pub const CREDIT_LIMIT: usize = 64;
pub const ARM_SETTLE: Duration = Duration::from_millis(80);
pub const REARM_AFTER: Duration = Duration::from_secs(1);
pub const SMOOTH_RUN_GAP: Duration = Duration::from_millis(120);

static ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_enabled(on: bool) -> bool {
    ENABLED.swap(on, Ordering::Relaxed) != on
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

#[derive(Debug)]
struct Credit {
    at: Instant,
    delta: f64,
    consent: Option<Consent>,
}

#[derive(Debug, Default)]
pub struct WheelZoom {
    accumulated: f64,
    gesture_trackpad: bool,
    smooth_run: Option<SmoothRun>,
    credits: Recent<TabId, TabCredits, 64>,
    armed: HashMap<TabId, Armed>,
}

#[derive(Debug, Default)]
struct TabCredits {
    queue: Ring<Credit, CREDIT_LIMIT>,
    last_reply: Option<Instant>,
}

impl TabCredits {
    fn drop_stale(&mut self, now: Instant) {
        while self
            .queue
            .pop_front_if(|credit| now.saturating_duration_since(credit.at) > CREDIT_LIFETIME)
            .is_some()
        {}
    }
}

#[derive(Clone, Copy, Debug)]
struct SmoothRun {
    last: Duration,
    command_throughout: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollDevice {
    Trackpad,
    Precise,
    Notched,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scroll {
    pub command: bool,
    pub device: ScrollDevice,
    pub phase: Phase,
    pub momentum: bool,
    pub at: Duration,
}

#[derive(Debug)]
struct Armed {
    since: Instant,
    pushed: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Unarmed,
    Settling,
    Page { rearm: bool },
}

#[derive(Debug, PartialEq)]
pub struct Redeemed {
    pub delta: f64,
    pub wheels: usize,
    pub consent: Option<Consent>,
}

pub fn wheel_delta(precise: bool, scrolling_delta_y: f64) -> f64 {
    if precise {
        scrolling_delta_y
    } else {
        f64::from(direction_of(scrolling_delta_y)) * ZOOM_STEP_DELTA
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    None,
    Began,
    Other,
}

impl WheelZoom {
    pub fn zooms(&mut self, scroll: Scroll) -> bool {
        let Scroll {
            command,
            device,
            phase,
            momentum,
            at,
        } = scroll;
        let trackpad = device == ScrollDevice::Trackpad;
        match phase {
            Phase::Began => self.gesture_trackpad = trackpad,
            Phase::None if !momentum => {
                self.gesture_trackpad = false;
                if device == ScrollDevice::Precise {
                    return self.smooth_run_held_command(command, at);
                }
            }
            _ => self.gesture_trackpad = self.gesture_trackpad || trackpad,
        }
        command && !self.gesture_trackpad
    }

    fn smooth_run_held_command(&mut self, command: bool, at: Duration) -> bool {
        let continued = self
            .smooth_run
            .filter(|run| at.saturating_sub(run.last) <= SMOOTH_RUN_GAP);
        let command_throughout = continued.map_or(command, |run| run.command_throughout && command);
        self.smooth_run = Some(SmoothRun {
            last: at,
            command_throughout,
        });
        command_throughout
    }

    pub fn steps(&mut self, delta: f64, began: bool) -> i32 {
        if began {
            self.accumulated = 0.0;
        }
        if direction_of(delta) != 0 && direction_of(delta) != direction_of(self.accumulated) {
            self.accumulated = 0.0;
        }
        self.accumulated += delta;
        let direction = direction_of(self.accumulated);
        let steps = (self.accumulated.abs() / ZOOM_STEP_DELTA).floor();
        self.accumulated -= f64::from(direction) * steps * ZOOM_STEP_DELTA;
        direction * steps as i32
    }

    pub fn route(&self, tab: &TabId, now: Instant) -> Route {
        let Some(armed) = self.armed.get(tab) else {
            return Route::Unarmed;
        };
        if now.saturating_duration_since(armed.since) < ARM_SETTLE {
            return Route::Settling;
        }
        Route::Page {
            rearm: now.saturating_duration_since(armed.pushed) > REARM_AFTER,
        }
    }

    pub fn armed_now(&mut self, tab: TabId, now: Instant) {
        self.armed.insert(
            tab,
            Armed {
                since: now,
                pushed: now,
            },
        );
    }

    pub fn rearmed(&mut self, tab: &TabId, now: Instant) {
        if let Some(armed) = self.armed.get_mut(tab) {
            armed.pushed = now;
        }
    }

    pub fn disarm_all(&mut self) -> Vec<TabId> {
        std::mem::take(&mut self.armed).into_keys().collect()
    }

    pub fn offer(&mut self, tab: TabId, delta: f64, now: Instant, consent: Option<Consent>) {
        let mut credits = self.credits.remove(&tab).unwrap_or_default();
        credits.drop_stale(now);
        credits.queue.push(Credit {
            at: now,
            delta,
            consent,
        });
        self.credits.insert(tab, credits);
    }

    pub fn redeem(&mut self, tab: &TabId, now: Instant) -> Option<Redeemed> {
        let credits = self.credits.get_mut(tab)?;
        credits.drop_stale(now);
        let previous = credits.last_reply.replace(now);
        let mut result = credits.queue.pop_front().map(|credit| Redeemed {
            delta: credit.delta,
            wheels: 1,
            consent: credit.consent,
        });
        if let (Some(sum), Some(previous)) = (&mut result, previous) {
            while let Some(credit) = credits.queue.pop_front_if(|credit| credit.at <= previous) {
                sum.delta += credit.delta;
                sum.wheels += 1;
            }
        }
        if credits.queue.is_empty() {
            self.credits.remove(tab);
        }
        result
    }
}

fn direction_of(value: f64) -> i32 {
    if value > 0.0 {
        1
    } else if value < 0.0 {
        -1
    } else {
        0
    }
}

pub fn runs_page_script(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("https:") || lower.starts_with("http:") || lower.starts_with("file:")
}

fn wheel() -> &'static Mutex<WheelZoom> {
    static WHEEL: OnceLock<Mutex<WheelZoom>> = OnceLock::new();
    WHEEL.get_or_init(|| Mutex::new(WheelZoom::default()))
}

pub(crate) fn coordinator() -> &'static OnceLock<Weak<AppCoordinator>> {
    static COORDINATOR: OnceLock<Weak<AppCoordinator>> = OnceLock::new();
    &COORDINATOR
}

fn pointer_target(me: &AppCoordinator, pointer: Option<&TabId>) -> Option<(TabId, String)> {
    let state = me.store().snapshot();
    let tab = state.tab(pointer?.as_str())?;
    Some((tab.id.clone(), tab.url.clone()))
}

pub fn steps_that_change_zoom(current: f64, steps: i32) -> u64 {
    let mut level = current;
    let mut changed = 0;
    for _ in 0..steps.unsigned_abs() {
        let next = crate::webkit::next_zoom(level, steps.signum());
        if (next - level).abs() > 1e-6 {
            changed += 1;
        }
        level = next;
    }
    changed
}

fn push_arm(me: &AppCoordinator, tab: &TabId) -> bool {
    let Some(engine) = me.engine() else {
        return false;
    };
    me.engine_tab(tab).is_some_and(|engine_tab| {
        engine
            .call_page(
                engine_tab,
                "commandWheel",
                &json!({"armed": true}).to_string(),
            )
            .is_ok()
    })
}

const USER_ZOOMS_KEPT: usize = 32;

type UserZooms = Recent<TabId, (), USER_ZOOMS_KEPT>;

fn user_zooms() -> &'static Mutex<UserZooms> {
    static USER_ZOOMS: OnceLock<Mutex<UserZooms>> = OnceLock::new();
    USER_ZOOMS.get_or_init(Mutex::default)
}

fn note_user_zoom(queue: &mut UserZooms, tab: TabId) {
    queue.insert(tab, ());
}

pub(crate) fn forget_tab(tab: &TabId) {
    if let Ok(mut wheel) = wheel().lock() {
        wheel.armed.remove(tab);
        wheel.credits.remove(tab);
    }
    if let Ok(mut queue) = user_zooms().lock() {
        queue.remove(tab);
    }
}

fn take_user_zooms_from(
    queue: &mut UserZooms,
    state: &ardia_state::BrowserState,
    window: &ardia_state::WindowId,
) -> Vec<TabId> {
    let mut taken = Vec::new();
    queue.retain(|tab, _| {
        let Some(listed) = state.tab(tab.as_str()) else {
            return false;
        };
        if &listed.window_id == window {
            taken.push(tab.clone());
            return false;
        }
        true
    });
    taken
}

pub fn take_user_zooms(
    state: &ardia_state::BrowserState,
    window: &ardia_state::WindowId,
) -> Vec<TabId> {
    let Ok(mut queue) = user_zooms().lock() else {
        return Vec::new();
    };
    take_user_zooms_from(&mut queue, state, window)
}

fn zoom(me: &AppCoordinator, tab: TabId, steps: i32, merged: bool, consent: Option<&Consent>) {
    if steps == 0 {
        return;
    }
    log::debug!("command-scroll zooms {tab} {steps:+}");
    let current = me
        .store()
        .snapshot()
        .tab(tab.as_str())
        .map(|t| t.zoom)
        .unwrap_or(1.0);
    let changed = steps_that_change_zoom(current, steps);
    ardia_telemetry::counts::add_for(consent, "command_scroll_zoom_steps", changed);
    if merged {
        ardia_telemetry::counts::add_for(consent, "command_scroll_zoom_merged_steps", changed);
    }
    for _ in 0..steps.unsigned_abs() {
        ardia_ui::UiHost::send(
            me,
            ardia_ui::HostCommand::ZoomStep(tab.clone(), steps.signum()),
        );
    }
    if changed > 0 {
        ardia_telemetry::counts::add_for(consent, "command_scroll_zoom_bubble_asks", 1);
        if let Ok(mut queue) = user_zooms().lock() {
            note_user_zoom(&mut queue, tab);
        }
        me.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
    }
}

fn disarm_tabs(me: &AppCoordinator, wheel: &mut WheelZoom) {
    let Some(engine) = me.engine() else {
        let _ = wheel.disarm_all();
        return;
    };
    for tab in wheel.disarm_all() {
        if let Some(engine_tab) = me.engine_tab(&tab) {
            let _ = engine.call_page(
                engine_tab,
                "commandWheel",
                &json!({"armed": false}).to_string(),
            );
        }
    }
}

pub fn arm(command_held: bool, pointer: Option<TabId>) {
    let Some(me) = coordinator().get().and_then(Weak::upgrade) else {
        return;
    };
    let Ok(mut wheel) = wheel().lock() else {
        return;
    };
    arm_on(&me, &mut wheel, command_held, pointer);
}

fn arm_on(me: &AppCoordinator, wheel: &mut WheelZoom, command_held: bool, pointer: Option<TabId>) {
    if !command_held && let Some(run) = &mut wheel.smooth_run {
        run.command_throughout = false;
    }
    if !command_held || !enabled() {
        disarm_tabs(me, wheel);
        return;
    }
    let Some((tab, url)) = pointer_target(me, pointer.as_ref()) else {
        return;
    };
    if !runs_page_script(&url) || wheel.route(&tab, Instant::now()) != Route::Unarmed {
        return;
    }
    if push_arm(me, &tab) {
        wheel.armed_now(tab, Instant::now());
    }
}

pub fn scrolled(scroll: Scroll, delta: f64, pointer: Option<TabId>) -> bool {
    let Some(me) = coordinator().get().and_then(Weak::upgrade) else {
        return false;
    };
    let Ok(mut wheel) = wheel().lock() else {
        return false;
    };
    scrolled_on(&me, &mut wheel, scroll, delta, pointer)
}

fn scrolled_on(
    me: &AppCoordinator,
    wheel: &mut WheelZoom,
    scroll: Scroll,
    delta: f64,
    pointer: Option<TabId>,
) -> bool {
    if !wheel.zooms(scroll) {
        disarm_tabs(me, wheel);
        return false;
    }
    if !enabled() || delta == 0.0 {
        return false;
    }
    let Some((tab, url)) = pointer_target(me, pointer.as_ref()) else {
        return false;
    };
    let consent = ardia_telemetry::counts::consent_in_scope();
    let now = Instant::now();
    if runs_page_script(&url) {
        match wheel.route(&tab, now) {
            Route::Page { rearm } => {
                if rearm && push_arm(me, &tab) {
                    wheel.rearmed(&tab, now);
                }
                wheel.offer(tab, delta, now, consent);
                return false;
            }
            Route::Settling => {}
            Route::Unarmed => {
                if push_arm(me, &tab) {
                    wheel.armed_now(tab.clone(), now);
                }
            }
        }
    }
    let steps = wheel.steps(delta, scroll.phase == Phase::Began);
    zoom(me, tab, steps, false, consent.as_ref());
    true
}

impl AppCoordinator {
    pub(crate) fn command_wheel_from_page(&self, tab: TabId, data: &Value) {
        if !data
            .get("dy")
            .and_then(Value::as_f64)
            .is_some_and(f64::is_finite)
        {
            return;
        }
        let handled = data.get("handled").and_then(Value::as_bool).unwrap_or(true);
        let Ok(mut wheel) = wheel().lock() else {
            return;
        };
        let Some(redeemed) = wheel.redeem(&tab, Instant::now()) else {
            return;
        };
        if handled {
            return;
        }
        let steps = wheel.steps(redeemed.delta, false);
        drop(wheel);
        zoom(
            self,
            tab,
            steps,
            redeemed.wheels > 1,
            redeemed.consent.as_ref(),
        );
    }

    pub(crate) fn apply_command_scroll_zoom(&self, on: bool) {
        if set_enabled(on) {
            log::info!("command-scroll zoom is {}", if on { "on" } else { "off" });
            if !on {
                arm(false, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phased(command: bool, trackpad: bool, phase: Phase, momentum: bool) -> Scroll {
        Scroll {
            command,
            device: if trackpad {
                ScrollDevice::Trackpad
            } else {
                ScrollDevice::Precise
            },
            phase,
            momentum,
            at: Duration::ZERO,
        }
    }

    fn notch(command: bool, at_ms: u64) -> Scroll {
        Scroll {
            command,
            device: ScrollDevice::Notched,
            phase: Phase::None,
            momentum: false,
            at: Duration::from_millis(at_ms),
        }
    }

    fn smooth(command: bool, at_ms: u64) -> Scroll {
        Scroll {
            device: ScrollDevice::Precise,
            ..notch(command, at_ms)
        }
    }

    fn gap_ms() -> u64 {
        SMOOTH_RUN_GAP.as_millis() as u64
    }

    #[test]
    fn a_mouse_wheel_with_command_zooms_but_a_trackpad_gesture_never_does() {
        let mut wheel = WheelZoom::default();
        assert!(wheel.zooms(notch(true, 0)));
        assert!(!wheel.zooms(notch(false, 0)));
        assert!(!wheel.zooms(phased(true, true, Phase::Began, false)));
        assert!(!wheel.zooms(phased(true, false, Phase::Other, false)));
        assert!(!wheel.zooms(phased(true, false, Phase::None, true)));
        assert!(wheel.zooms(notch(true, 0)));
    }

    #[test]
    fn command_pressed_during_a_smooth_scroll_tail_does_not_zoom_until_the_tail_ends() {
        let mut wheel = WheelZoom::default();
        assert!(!wheel.zooms(smooth(false, 1_000)));
        assert!(!wheel.zooms(smooth(false, 1_016)));
        assert!(!wheel.zooms(smooth(true, 1_032)));
        assert!(!wheel.zooms(smooth(true, 1_048)));
        let last = 1_048 + gap_ms();
        assert!(!wheel.zooms(smooth(true, last)));
        assert!(wheel.zooms(smooth(true, last + gap_ms() + 1)));
        assert!(wheel.zooms(smooth(true, last + gap_ms() + 17)));
    }

    #[test]
    fn a_smooth_command_scroll_from_rest_zooms_at_once() {
        let mut wheel = WheelZoom::default();
        assert!(wheel.zooms(smooth(true, 5_000)));
        assert!(wheel.zooms(smooth(true, 5_016)));
        assert!(!wheel.zooms(smooth(false, 6_000)));
        assert!(wheel.zooms(smooth(true, 6_001 + gap_ms())));
    }

    #[test]
    fn letting_go_of_command_ends_zooming_for_the_rest_of_that_smooth_run() {
        let mut wheel = WheelZoom::default();
        assert!(wheel.zooms(smooth(true, 0)));
        assert!(!wheel.zooms(smooth(false, 16)));
        assert!(!wheel.zooms(smooth(true, 32)));
        assert!(wheel.zooms(smooth(true, 33 + gap_ms())));
    }

    #[test]
    fn releasing_and_repressing_command_between_smooth_events_stops_zooming() {
        use std::sync::Arc;

        let app = AppCoordinator::new(
            Arc::new(crate::test_fixtures::fresh_store(
                ardia_state::ids::IdGen::with_launch("smooth"),
            )),
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::CoordinatorConfig::default(),
        );
        let mut wheel = WheelZoom::default();
        assert!(wheel.zooms(smooth(true, 1_000)));
        arm_on(&app, &mut wheel, false, None);
        arm_on(&app, &mut wheel, true, None);
        assert!(!wheel.zooms(smooth(true, 1_100)));
        assert!(!wheel.zooms(smooth(true, 1_116)));
        assert!(wheel.zooms(smooth(true, 1_117 + gap_ms())));
    }

    #[test]
    fn classic_wheel_notches_decide_on_their_own_and_leave_a_smooth_tail_suppressed() {
        let mut wheel = WheelZoom::default();
        assert!(!wheel.zooms(notch(false, 0)));
        assert!(wheel.zooms(notch(true, 10)));
        assert!(!wheel.zooms(smooth(false, 1_000)));
        assert!(wheel.zooms(notch(true, 1_010)));
        assert!(!wheel.zooms(smooth(true, 1_020)));
        assert!(!wheel.zooms(notch(false, 1_030)));
        assert!(wheel.zooms(notch(true, 1_040)));
        assert!(!wheel.zooms(smooth(true, 1_050)));
    }

    #[test]
    fn a_trackpad_gesture_never_extends_or_restarts_a_smooth_run() {
        let mut wheel = WheelZoom::default();
        assert!(!wheel.zooms(smooth(false, 0)));
        assert!(!wheel.zooms(phased(true, true, Phase::Began, false)));
        assert!(!wheel.zooms(smooth(true, 16)));
    }

    fn ms(base: Instant, millis: u64) -> Instant {
        base + Duration::from_millis(millis)
    }

    fn reply_steps(wheel: &mut WheelZoom, tab: &TabId, at: Instant, handled: bool) -> (i32, usize) {
        let Some(redeemed) = wheel.redeem(tab, at) else {
            return (0, 0);
        };
        if handled {
            return (0, redeemed.wheels);
        }
        (wheel.steps(redeemed.delta, false), redeemed.wheels)
    }

    #[test]
    fn slow_notched_wheel_clicks_under_one_line_zoom_one_step_each() {
        let mut wheel = WheelZoom::default();
        for _ in 0..3 {
            assert_eq!(wheel.steps(wheel_delta(false, 0.1), false), 1);
        }
        for _ in 0..2 {
            assert_eq!(wheel.steps(wheel_delta(false, -0.3), false), -1);
        }
    }

    #[test]
    fn precise_scrolls_still_add_up_their_points_and_a_turn_starts_over() {
        let mut wheel = WheelZoom::default();
        assert_eq!(wheel.steps(12.0, false), 0);
        assert_eq!(wheel.steps(12.0, false), 0);
        assert_eq!(wheel.steps(12.0, false), 1);
        assert_eq!(wheel.steps(-20.0, false), 0);
        assert_eq!(wheel.steps(-20.0, false), -1);
        assert_eq!(wheel.steps(25.0, true), 0);
        assert_eq!(wheel.steps(95.0, false), 4);
    }

    #[test]
    fn a_quick_burst_merged_by_the_page_zooms_one_step_per_click() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        for i in 0..5 {
            wheel.offer(tab.clone(), wheel_delta(false, 1.0), ms(base, i), None);
        }
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 10), false), (1, 1));
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 40), false), (4, 4));
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 60), false), (0, 0));
    }

    #[test]
    fn a_merged_burst_zooms_by_the_signed_sum_of_its_clicks() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        for (i, dy) in [1.0, 1.0, -1.0, 1.0].into_iter().enumerate() {
            wheel.offer(
                tab.clone(),
                wheel_delta(false, dy),
                ms(base, i as u64),
                None,
            );
        }
        let first = reply_steps(&mut wheel, &tab, ms(base, 10), false).0;
        let rest = reply_steps(&mut wheel, &tab, ms(base, 40), false).0;
        assert_eq!(first + rest, 2);
    }

    #[test]
    fn a_page_that_cancels_only_its_first_wheel_keeps_that_click_and_the_rest_zoom() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        for i in 0..5 {
            wheel.offer(tab.clone(), 30.0, ms(base, i), None);
        }
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 10), true), (0, 1));
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 40), false), (4, 4));
    }

    #[test]
    fn a_page_that_cancels_every_wheel_after_the_first_zooms_only_for_the_first() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        for i in 0..5 {
            wheel.offer(tab.clone(), 30.0, ms(base, i), None);
        }
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 10), false), (1, 1));
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 40), true), (0, 4));
    }

    #[test]
    fn retained_wheel_replies_plateau() {
        let mut wheel = WheelZoom::default();
        let now = Instant::now();
        for n in 0..10_000 {
            let tab = TabId::from(format!("tab-{n}"));
            wheel.offer(tab.clone(), 1., now, None);
            assert!(wheel.redeem(&tab, now).is_some());
        }
        assert!(wheel.credits.is_empty());
    }

    #[test]
    fn a_reply_spends_only_its_own_tabs_credits_and_stale_ones_are_dropped() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let other = TabId::from("t-2");
        let base = Instant::now();
        wheel.offer(other.clone(), 30.0, base, None);
        wheel.offer(tab.clone(), -30.0, ms(base, 1), None);
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 5), false), (-1, 1));
        assert_eq!(
            reply_steps(&mut wheel, &other, ms(base, 600), false),
            (0, 0)
        );
    }

    #[test]
    fn a_reply_carries_the_consent_its_first_click_was_offered_under() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        let then = Consent::from_epoch("scroll-zoom-offer");
        wheel.offer(tab.clone(), 30.0, base, then.clone());
        let redeemed = wheel.redeem(&tab, ms(base, 5)).expect("credit");
        assert!(then.is_some());
        assert_eq!(redeemed.consent, then);
    }

    #[test]
    fn only_steps_that_move_the_zoom_are_counted() {
        assert_eq!(steps_that_change_zoom(1.0, 3), 3);
        assert_eq!(steps_that_change_zoom(4.0, 3), 1);
        assert_eq!(steps_that_change_zoom(0.25, -2), 0);
        assert_eq!(steps_that_change_zoom(1.0, 0), 0);
    }

    #[test]
    fn a_wheel_before_the_page_can_listen_zooms_here_and_never_reaches_the_page() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        assert_eq!(wheel.route(&tab, base), Route::Unarmed);
        wheel.armed_now(tab.clone(), base);
        assert_eq!(wheel.route(&tab, base), Route::Settling);
        assert_eq!(wheel.route(&tab, ms(base, 20)), Route::Settling);
        assert_eq!(
            wheel.route(&tab, base + ARM_SETTLE),
            Route::Page { rearm: false }
        );
        assert_eq!(
            wheel.route(&TabId::from("t-2"), base + ARM_SETTLE),
            Route::Unarmed
        );
    }

    #[test]
    fn a_hold_re_arms_the_page_a_second_after_the_last_push_without_settling_again() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        wheel.armed_now(tab.clone(), base);
        let later = base + REARM_AFTER + Duration::from_millis(1);
        assert_eq!(wheel.route(&tab, later), Route::Page { rearm: true });
        wheel.rearmed(&tab, later);
        assert_eq!(wheel.route(&tab, later), Route::Page { rearm: false });
        wheel.disarm_all();
        assert_eq!(wheel.route(&tab, later), Route::Unarmed);
    }

    #[test]
    fn a_notch_with_command_down_and_every_notch_after_it_zoom_one_step_each() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        wheel.armed_now(tab.clone(), base);
        let mut steps = 0;
        for at in [0, 8, 16, 24] {
            assert_eq!(wheel.route(&tab, ms(base, at)), Route::Settling);
            steps += wheel.steps(wheel_delta(false, 1.0), false);
        }
        for at in [120, 140] {
            assert_eq!(
                wheel.route(&tab, ms(base, at)),
                Route::Page { rearm: false }
            );
            wheel.offer(tab.clone(), wheel_delta(false, 1.0), ms(base, at), None);
        }
        steps += reply_steps(&mut wheel, &tab, ms(base, 150), false).0;
        steps += reply_steps(&mut wheel, &tab, ms(base, 170), false).0;
        assert_eq!(steps, 6);
    }

    #[test]
    fn a_command_wheel_over_the_inactive_split_pane_zooms_that_pane() {
        use ardia_engine::mock::MockCall;
        use ardia_engine::{BrowserEngine, MockBrowserEngine, TabCommand};
        use ardia_state::actions::{Action, NewTab};
        use ardia_state::model::Orientation;
        use std::sync::Arc;

        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("wheel"),
        ));
        let engine = Arc::new(MockBrowserEngine::started());
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(store, shared, crate::CoordinatorConfig::default());
        app.set_waker(|| {});
        app.start();
        let pump = || {
            for _ in 0..12 {
                app.poll_parked();
                if app.pump().rounds == 0 && app.poll_parked() == 0 {
                    break;
                }
            }
        };
        pump();
        let window = app.store().snapshot().window_order[0].clone();
        let open = |url: &str| {
            let tab = app
                .dispatch_action(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(url.into()),
                        ..NewTab::default()
                    },
                })
                .unwrap()
                .tab
                .unwrap();
            pump();
            tab
        };
        let left = open("https://left.example/");
        let right = open("https://right.example/");
        app.dispatch_action(Action::SplitTabs {
            tabs: vec![left.clone(), right.clone()],
            orientation: Orientation::Horizontal,
        })
        .unwrap();
        app.dispatch_action(Action::ActivateTab { tab: left.clone() })
            .unwrap();
        pump();
        let state = app.store().snapshot();
        assert_eq!(
            state.active_tab(window.as_str()).map(|t| t.id.clone()),
            Some(left.clone())
        );
        assert!(state.split_of(left.as_str()).is_some());
        let (left_engine, right_engine) = (
            app.engine_tab(&left).expect("left is live"),
            app.engine_tab(&right).expect("right is live"),
        );
        engine.take_calls();
        let mut wheel = WheelZoom::default();
        let zoomed = scrolled_on(
            &app,
            &mut wheel,
            notch(true, 0),
            wheel_delta(false, 1.0),
            Some(right.clone()),
        );
        assert!(zoomed, "the wheel over a page zooms");
        let zoom_steps: Vec<_> = engine
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::Tab(tab, TabCommand::ZoomStep { direction }) => Some((tab, direction)),
                _ => None,
            })
            .collect();
        assert_eq!(zoom_steps.len(), 1, "{zoom_steps:?}");
        assert_eq!(
            zoom_steps[0].0, right_engine,
            "the pane under the pointer zooms"
        );
        assert_ne!(zoom_steps[0].0, left_engine);
        assert!(
            take_user_zooms(&app.store().snapshot(), &window).contains(&right),
            "the zoom asks the window for its bubble"
        );
        assert!(
            !scrolled_on(
                &app,
                &mut WheelZoom::default(),
                notch(true, 0),
                wheel_delta(false, 0.0),
                Some(right.clone()),
            ),
            "zero vertical delta never zooms or swallows horizontal scroll"
        );
        let mut armed_wheel = WheelZoom::default();
        armed_wheel.armed_now(right.clone(), Instant::now());
        engine.take_calls();
        assert!(
            !scrolled_on(
                &app,
                &mut armed_wheel,
                phased(true, true, Phase::Began, false),
                wheel_delta(true, 40.0),
                Some(right.clone()),
            ),
            "trackpad gesture with command held does not zoom"
        );
        assert_eq!(
            armed_wheel.route(&right, Instant::now()),
            Route::Unarmed,
            "a non-zooming scroll disarms previously armed tabs"
        );
        let mut phased_mouse = WheelZoom::default();
        assert!(
            phased_mouse.zooms(phased(true, false, Phase::Began, false)),
            "a phased non-trackpad mouse zooms on gesture begin"
        );
        assert!(
            phased_mouse.zooms(phased(true, false, Phase::Other, false)),
            "a phased non-trackpad mouse zooms during changed events"
        );
        assert!(
            phased_mouse.zooms(phased(true, false, Phase::None, true)),
            "a phased non-trackpad mouse zooms during momentum"
        );
        assert!(
            !scrolled_on(
                &app,
                &mut WheelZoom::default(),
                notch(true, 0),
                wheel_delta(false, 1.0),
                None,
            ),
            "with no page under the pointer the wheel scrolls"
        );
        let mut tail_wheel = WheelZoom::default();
        engine.take_calls();
        assert!(!scrolled_on(
            &app,
            &mut tail_wheel,
            smooth(false, 1_000),
            wheel_delta(true, 40.0),
            None,
        ));
        assert!(
            !scrolled_on(
                &app,
                &mut tail_wheel,
                smooth(true, 1_016),
                wheel_delta(true, 40.0),
                Some(right.clone()),
            ),
            "command pressed during a smooth-scroll tail lets the page scroll"
        );
        assert!(
            !engine
                .calls()
                .into_iter()
                .any(|call| matches!(call, MockCall::Tab(_, TabCommand::ZoomStep { .. }))),
            "a smooth-scroll tail never zooms the page"
        );
        assert!(
            scrolled_on(
                &app,
                &mut tail_wheel,
                smooth(true, 1_017 + gap_ms()),
                wheel_delta(true, 40.0),
                Some(right),
            ),
            "a command scroll after the tail ends zooms"
        );
    }

    #[test]
    fn user_zooms_stay_bounded_and_go_to_their_own_window() {
        let mut queue = UserZooms::default();
        for n in 0..(USER_ZOOMS_KEPT + 8) {
            note_user_zoom(&mut queue, TabId::from(format!("t{n}")));
        }
        note_user_zoom(&mut queue, TabId::from("t9".to_owned()));
        assert_eq!(queue.len(), USER_ZOOMS_KEPT);
        assert_eq!(
            queue.iter().last().map(|(tab, _)| tab),
            Some(&TabId::from("t9".to_owned()))
        );
        assert_eq!(
            take_user_zooms_from(
                &mut queue,
                &ardia_state::BrowserState::default(),
                &ardia_state::WindowId::from("w".to_owned())
            ),
            Vec::<TabId>::new()
        );
        assert!(queue.is_empty(), "zooms of closed tabs are dropped");
    }

    #[test]
    fn only_web_and_file_pages_run_the_page_script() {
        assert!(runs_page_script("https://a.example"));
        assert!(runs_page_script("file:///tmp/x.html"));
        assert!(!runs_page_script("ardia://settings"));
        assert!(!runs_page_script(""));
    }
}
