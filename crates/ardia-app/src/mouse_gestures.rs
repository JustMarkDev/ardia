#[cfg(any(test, target_os = "macos"))]
mod dispatch;
pub mod strokes;

#[cfg_attr(target_os = "macos", path = "mouse_gestures/mac.rs")]
mod platform;

#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, Weak};

use ardia_state::commands::Command;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, TabId, WindowId};
use serde_json::{Value, json};

use crate::control_scope::PerScope;
use crate::coordinator::AppCoordinator;
pub use platform::{cancel, driving, shut_down};
pub use strokes::{GestureAction, Point, Strokes};

pub const LOST_RELEASE_SECONDS: f64 = 0.5;
pub const STALE_REPLAY_SECONDS: f64 = 1.0;
pub const RELEASE_WATCH_SECONDS: f64 = 0.25;
const TAB_COMMANDS: [&str; 4] = ["back", "forward", "reload", "closeTab"];
const LITTLE_ARDIA_IGNORES: [&str; 1] = ["newTab"];
const DEVICE_INDEPENDENT_FLAGS: u64 = 0xffff_0000;
const CAPS_LOCK: u64 = 1 << 16;
const NUMERIC_PAD: u64 = 1 << 21;
const FUNCTION: u64 = 1 << 23;

static ENABLED: AtomicBool = AtomicBool::new(false);

pub fn modifiers_allow(flags: u64) -> bool {
    flags & DEVICE_INDEPENDENT_FLAGS & !(CAPS_LOCK | NUMERIC_PAD | FUNCTION) == 0
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Down,
    Dragged,
    Up,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub window: WindowId,
    pub tab: TabId,
    pub page: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Outcome {
    #[default]
    None,
    Passed,
    Tracking,
    Menu,
    Cancelled,
    PageGone,
    Unrecognized,
    Abandoned,
    Dropped(&'static str),
    Ran(&'static str),
}

impl Outcome {
    pub fn label(&self) -> String {
        match self {
            Outcome::None => "none".into(),
            Outcome::Passed => "passed".into(),
            Outcome::Tracking => "tracking".into(),
            Outcome::Menu => "menu".into(),
            Outcome::Cancelled => "cancelled".into(),
            Outcome::PageGone => "pageGone".into(),
            Outcome::Unrecognized => "unrecognized".into(),
            Outcome::Abandoned => "abandoned".into(),
            Outcome::Dropped(command) => format!("dropped:{command}"),
            Outcome::Ran(command) => (*command).into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Pass,
    Swallow,
    Draw {
        points: Vec<Point>,
        title: Option<&'static str>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Release {
    Pass,
    Cancelled,
    PageGone,
    Replay,
    Unrecognized,
    Run { site: Site, action: GestureAction },
}

#[derive(Clone, Debug)]
struct Tracking {
    site: Site,
    at: Point,
    timestamp: f64,
    strokes: Strokes,
    cancelled: bool,
    driven: bool,
    released_since: Option<f64>,
}

#[derive(Debug, Default)]
pub struct Tracker {
    tracking: Option<Tracking>,
    replays: ardia_engine::recent::Ring<(Kind, f64), 2>,
    outcome: Outcome,
}

impl Tracker {
    pub fn is_tracking(&self) -> bool {
        self.tracking.is_some()
    }

    pub fn outcome(&self) -> &Outcome {
        &self.outcome
    }

    pub fn site(&self) -> Option<&Site> {
        self.tracking.as_ref().map(|t| &t.site)
    }

    pub fn pressed(&self) -> Option<(Site, Point)> {
        self.tracking.as_ref().map(|t| (t.site.clone(), t.at))
    }

    pub fn clear(&mut self) {
        self.tracking = None;
        self.replays.clear();
    }

    pub fn queued_replays(&self) -> usize {
        self.replays.len()
    }

    pub fn lets_through(&mut self, kind: Kind, timestamp: f64) -> bool {
        self.replays
            .retain(|(_, queued)| (timestamp - queued).abs() <= STALE_REPLAY_SECONDS);
        match self.replays.front() {
            Some(&(queued, at)) if queued == kind && at == timestamp => {
                self.replays.pop_front();
                true
            }
            _ => false,
        }
    }

    pub fn press(
        &mut self,
        timestamp: f64,
        site: Option<Site>,
        at: Point,
        screen: Point,
        driven: bool,
    ) -> Verdict {
        self.tracking = None;
        self.replays
            .retain(|(_, queued)| timestamp - queued <= STALE_REPLAY_SECONDS);
        let Some(site) = site else {
            self.outcome = Outcome::Passed;
            return Verdict::Pass;
        };
        self.tracking = Some(Tracking {
            site,
            at,
            timestamp,
            strokes: Strokes::new(screen),
            cancelled: false,
            driven,
            released_since: None,
        });
        self.outcome = Outcome::Tracking;
        Verdict::Swallow
    }

    pub fn drag(&mut self, screen: Point) -> Verdict {
        let Some(tracking) = self.tracking.as_mut() else {
            return Verdict::Pass;
        };
        if tracking.cancelled || !tracking.strokes.add(screen) || !tracking.strokes.is_gesture() {
            return Verdict::Swallow;
        }
        Verdict::Draw {
            points: tracking.strokes.points().to_vec(),
            title: tracking.strokes.action().map(|action| action.title),
        }
    }

    pub fn release(
        &mut self,
        timestamp: f64,
        screen: Point,
        enabled: bool,
        still_there: impl FnOnce(&Site, Point) -> bool,
    ) -> Release {
        let Some(mut tracking) = self.tracking.take() else {
            return Release::Pass;
        };
        tracking.strokes.add(screen);
        if tracking.cancelled || !enabled {
            self.outcome = Outcome::Cancelled;
            return Release::Cancelled;
        }
        if !still_there(&tracking.site, tracking.at) {
            self.outcome = Outcome::PageGone;
            return Release::PageGone;
        }
        if !tracking.strokes.is_gesture() {
            self.outcome = Outcome::Menu;
            self.replays.clear();
            self.replays.push((Kind::Down, tracking.timestamp));
            self.replays.push((Kind::Up, timestamp));
            return Release::Replay;
        }
        match tracking.strokes.action() {
            Some(action) => Release::Run {
                site: tracking.site,
                action,
            },
            None => {
                self.outcome = Outcome::Unrecognized;
                Release::Unrecognized
            }
        }
    }

    pub fn ran(&mut self, action: GestureAction, ran: bool) {
        self.outcome = if ran {
            Outcome::Ran(action.command)
        } else {
            Outcome::Dropped(action.command)
        };
    }

    pub fn cancel(&mut self) -> bool {
        match self.tracking.as_mut() {
            Some(tracking) if !tracking.cancelled => {
                tracking.cancelled = true;
                true
            }
            _ => false,
        }
    }

    pub fn watch(&mut self, now: f64, right_button_down: bool) -> bool {
        let Some(tracking) = self.tracking.as_mut() else {
            return false;
        };
        if tracking.driven {
            return false;
        }
        if right_button_down {
            tracking.released_since = None;
            return false;
        }
        let Some(since) = tracking.released_since else {
            tracking.released_since = Some(now);
            return false;
        };
        if now - since <= LOST_RELEASE_SECONDS {
            return false;
        }
        self.tracking = None;
        self.outcome = Outcome::Abandoned;
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Drop,
    Little,
    Regular { activate: bool, targeted: bool },
}

pub fn admits(state: &BrowserState, window: &WindowId, tab: &TabId) -> bool {
    let Some(shown) = state.window(window.as_str()) else {
        return false;
    };
    shown.kind.has_tabs()
        && state.shown_peek(window.as_str()).is_none()
        && state
            .tab(tab.as_str())
            .is_some_and(|t| t.window_id == *window && !t.live.peek)
}

pub fn route(state: &BrowserState, window: &WindowId, tab: &TabId, command: &str) -> Route {
    let Some(shown) = state.window(window.as_str()) else {
        return Route::Drop;
    };
    if !shown.kind.has_tabs()
        || state
            .tab(tab.as_str())
            .is_none_or(|t| t.window_id != *window)
    {
        return Route::Drop;
    }
    if shown.kind == WindowKind::LittleArdia {
        let allowed = !LITTLE_ARDIA_IGNORES.contains(&command)
            && Command::parse_id(command)
                .is_some_and(|(command, _)| command.allowed_in_little_ardia());
        return if allowed { Route::Little } else { Route::Drop };
    }
    let active = state.active_tab(window.as_str()).map(|t| t.id.clone());
    let activate = active.as_ref() != Some(tab)
        && active
            .and_then(|active| state.split_of(active.as_str()))
            .is_some_and(|split| split.contains(tab.as_str()));
    Route::Regular {
        activate,
        targeted: TAB_COMMANDS.contains(&command),
    }
}

pub fn little_target(site: &Site, command: &str) -> (WindowId, Option<TabId>) {
    let tab = TAB_COMMANDS.contains(&command).then(|| site.tab.clone());
    (site.window.clone(), tab)
}

static TRACKER: PerScope<Tracker> = PerScope::new();

pub fn tracker<R>(run: impl FnOnce(&mut Tracker) -> R) -> R {
    TRACKER.with(run)
}

fn coordinator() -> &'static OnceLock<Weak<AppCoordinator>> {
    static COORDINATOR: OnceLock<Weak<AppCoordinator>> = OnceLock::new();
    &COORDINATOR
}

pub fn install(coordinator_ref: Weak<AppCoordinator>) {
    if coordinator().set(coordinator_ref).is_ok() {
        platform::install();
    }
}

pub fn test_report() -> Value {
    let (outcome, tracking, replays, site) = tracker(|tracker| {
        (
            tracker.outcome().label(),
            tracker.is_tracking(),
            tracker.queued_replays(),
            tracker
                .site()
                .map(|site| json!({ "window": site.window.as_str(), "tab": site.tab.as_str() })),
        )
    });
    let trail = platform::trail_report();
    json!({
        "enabled": enabled(),
        "outcome": outcome,
        "tracking": tracking,
        "replays": replays,
        "site": site,
        "trail": trail,
    })
}

impl AppCoordinator {
    pub(crate) fn apply_mouse_gestures(&self, on: bool) {
        if ENABLED.swap(on, Ordering::AcqRel) == on {
            return;
        }
        log::info!("mouse gestures are {}", if on { "on" } else { "off" });
        if !on {
            cancel();
        }
    }
}
