use std::sync::Arc;

use ardia_engine::mock::MockCall;
use ardia_engine::{BrowserEngine, MockBrowserEngine, TabCommand};
use ardia_state::actions::{Action, NewTab};
use ardia_state::model::Orientation;
use ardia_state::windows::WindowKind;
use ardia_state::{TabId, WindowId};

use super::*;
use crate::coordinator::AppCoordinator;

const SHIFT: u64 = 1 << 17;
const CONTROL: u64 = 1 << 18;
const OPTION: u64 = 1 << 19;
const COMMAND: u64 = 1 << 20;

fn site(tab: &str) -> Site {
    Site {
        window: WindowId::new("w"),
        tab: TabId::new(tab),
        page: 0xbeef,
    }
}

fn origin() -> Point {
    Point::new(400.0, 400.0)
}

fn pressed(tracker: &mut Tracker, timestamp: f64) -> Verdict {
    tracker.press(timestamp, Some(site("t")), origin(), origin(), false)
}

fn drawn(tracker: &mut Tracker, moves: &[(f64, f64)]) -> Vec<Verdict> {
    let mut at = origin();
    let mut out = Vec::new();
    for (dx, dy) in moves {
        for _ in 0..10 {
            at = Point::new(at.x + dx / 10.0, at.y + dy / 10.0);
            out.push(tracker.drag(at));
        }
    }
    out
}

fn last_point(moves: &[(f64, f64)]) -> Point {
    let (dx, dy) = moves
        .iter()
        .fold((0.0, 0.0), |(x, y), (dx, dy)| (x + dx, y + dy));
    Point::new(origin().x + dx, origin().y + dy)
}

#[test]
fn only_a_bare_right_button_starts_a_gesture_while_lock_keys_and_fn_are_ignored() {
    assert!(modifiers_allow(0));
    assert!(modifiers_allow(1 << 16));
    assert!(modifiers_allow((1 << 21) | (1 << 23)));
    assert!(
        modifiers_allow(0x0000_0100),
        "device-dependent bits are ignored"
    );
    for held in [SHIFT, CONTROL, OPTION, COMMAND, COMMAND | (1 << 16)] {
        assert!(!modifiers_allow(held), "{held:#x}");
    }
}

#[test]
fn a_press_off_a_page_passes_and_so_do_its_drag_and_release() {
    let mut tracker = Tracker::default();
    assert_eq!(
        tracker.press(1.0, None, origin(), origin(), false),
        Verdict::Pass
    );
    assert_eq!(tracker.outcome(), &Outcome::Passed);
    assert_eq!(tracker.drag(Point::new(300.0, 400.0)), Verdict::Pass);
    assert_eq!(
        tracker.release(1.2, Point::new(300.0, 400.0), true, |_, _| true),
        Release::Pass
    );
}

#[test]
fn the_press_and_drags_are_swallowed_and_the_trail_shows_only_once_it_is_a_gesture() {
    let mut tracker = Tracker::default();
    assert_eq!(pressed(&mut tracker, 1.0), Verdict::Swallow);
    assert!(tracker.is_tracking());
    assert_eq!(
        tracker.drag(Point::new(410.0, 404.0)),
        Verdict::Swallow,
        "a jitter shows nothing"
    );
    let verdicts = drawn(&mut tracker, &[(-120.0, 0.0)]);
    assert!(verdicts.iter().all(|v| *v != Verdict::Pass));
    match verdicts.last() {
        Some(Verdict::Draw { points, title }) => {
            assert_eq!(*title, Some("Back"));
            assert_eq!(points.first(), Some(&origin()));
            assert!(points.len() > 2);
        }
        other => panic!("expected the trail, got {other:?}"),
    }
}

#[test]
fn a_right_click_without_a_stroke_is_handed_back_as_its_press_then_release() {
    let mut tracker = Tracker::default();
    pressed(&mut tracker, 10.0);
    tracker.drag(Point::new(403.0, 398.0));
    assert_eq!(
        tracker.release(10.2, Point::new(403.0, 398.0), true, |_, _| true),
        Release::Replay
    );
    assert_eq!(tracker.outcome(), &Outcome::Menu);
    assert_eq!(tracker.queued_replays(), 2);
    assert!(
        !tracker.lets_through(Kind::Up, 10.2),
        "the press comes first"
    );
    assert!(
        !tracker.lets_through(Kind::Down, 10.1),
        "only the press it swallowed"
    );
    assert!(tracker.lets_through(Kind::Down, 10.0));
    assert!(
        !tracker.lets_through(Kind::Down, 10.0),
        "each is let through once"
    );
    assert!(tracker.lets_through(Kind::Up, 10.2));
    assert_eq!(tracker.queued_replays(), 0);
}

#[test]
fn replays_never_handed_back_are_dropped_by_the_next_press_once_stale() {
    let mut tracker = Tracker::default();
    pressed(&mut tracker, 10.0);
    tracker.release(10.1, origin(), true, |_, _| true);
    assert_eq!(tracker.queued_replays(), 2);
    tracker.press(10.5, None, origin(), origin(), false);
    assert_eq!(tracker.queued_replays(), 2, "still fresh");
    tracker.press(11.2, None, origin(), origin(), false);
    assert_eq!(tracker.queued_replays(), 0);
}

#[test]
fn a_drawn_gesture_runs_its_action_on_the_page_it_was_drawn_on() {
    let mut tracker = Tracker::default();
    pressed(&mut tracker, 1.0);
    let moves = [(0.0, -100.0), (100.0, 0.0)];
    drawn(&mut tracker, &moves);
    let mut asked = None;
    let release = tracker.release(1.5, last_point(&moves), true, |site, at| {
        asked = Some((site.clone(), at));
        true
    });
    assert_eq!(
        asked,
        Some((site("t"), origin())),
        "the release checks the page under the press point"
    );
    match release {
        Release::Run {
            site: ran_on,
            action,
        } => {
            assert_eq!(ran_on, site("t"));
            assert_eq!(action.command, "closeTab");
            tracker.ran(action, true);
            assert_eq!(tracker.outcome().label(), "closeTab");
            tracker.ran(action, false);
            assert_eq!(tracker.outcome().label(), "dropped:closeTab");
        }
        other => panic!("expected a run, got {other:?}"),
    }
    assert_eq!(
        tracker.queued_replays(),
        0,
        "a gesture never reaches the page"
    );
}

#[test]
fn a_release_over_a_page_that_changed_runs_nothing() {
    let mut tracker = Tracker::default();
    pressed(&mut tracker, 1.0);
    drawn(&mut tracker, &[(-100.0, 0.0)]);
    assert_eq!(
        tracker.release(1.5, Point::new(300.0, 400.0), true, |_, _| false),
        Release::PageGone
    );
    assert_eq!(tracker.outcome().label(), "pageGone");
    pressed(&mut tracker, 2.0);
    assert_eq!(
        tracker.release(2.1, origin(), true, |_, _| false),
        Release::PageGone,
        "nor is a click handed to a page that left"
    );
    assert_eq!(tracker.queued_replays(), 0);
}

#[test]
fn a_cancelled_gesture_hides_its_trail_and_its_release_runs_nothing() {
    let mut tracker = Tracker::default();
    pressed(&mut tracker, 1.0);
    drawn(&mut tracker, &[(-100.0, 0.0)]);
    assert!(tracker.cancel(), "the trail closes");
    assert!(!tracker.cancel(), "once");
    assert_eq!(
        tracker.drag(Point::new(200.0, 400.0)),
        Verdict::Swallow,
        "no trail comes back"
    );
    assert_eq!(
        tracker.release(1.5, Point::new(200.0, 400.0), true, |_, _| true),
        Release::Cancelled
    );
    assert_eq!(tracker.outcome().label(), "cancelled");
    pressed(&mut tracker, 2.0);
    drawn(&mut tracker, &[(-100.0, 0.0)]);
    assert_eq!(
        tracker.release(2.5, Point::new(300.0, 400.0), false, |_, _| true),
        Release::Cancelled,
        "turning the setting off before the release cancels too"
    );
    pressed(&mut tracker, 3.0);
    tracker.cancel();
    assert_eq!(
        tracker.release(3.1, origin(), true, |_, _| true),
        Release::Cancelled,
        "a cancelled right-click isn't handed back"
    );
}

#[test]
fn a_shape_with_no_action_is_swallowed_and_runs_nothing() {
    let mut tracker = Tracker::default();
    pressed(&mut tracker, 1.0);
    let moves = [(0.0, -100.0), (0.0, 100.0)];
    drawn(&mut tracker, &moves);
    assert_eq!(
        tracker.release(1.5, last_point(&moves), true, |_, _| true),
        Release::Unrecognized
    );
    assert_eq!(tracker.queued_replays(), 0);
}

#[test]
fn a_release_that_never_arrives_is_dropped_once_the_button_is_up_half_a_second() {
    let mut tracker = Tracker::default();
    pressed(&mut tracker, 1.0);
    assert!(!tracker.watch(1.25, true));
    assert!(!tracker.watch(1.5, false), "the button just came up");
    assert!(!tracker.watch(1.75, true), "it went down again");
    assert!(!tracker.watch(2.0, false));
    assert!(!tracker.watch(2.5, false), "half a second isn't over yet");
    assert!(tracker.watch(2.75, false));
    assert!(!tracker.is_tracking());
    assert_eq!(tracker.outcome().label(), "abandoned");
    assert_eq!(
        tracker.release(2.8, origin(), true, |_, _| true),
        Release::Pass,
        "the late release is left alone"
    );
    tracker.press(5.0, Some(site("t")), origin(), origin(), true);
    assert!(!tracker.watch(5.25, false));
    assert!(
        !tracker.watch(9.0, false),
        "a driven gesture has no button to watch"
    );
}

fn store() -> Arc<ardia_state::BrowserStore> {
    Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("gestures"),
    ))
}

fn open_window(store: &ardia_state::BrowserStore, kind: WindowKind) -> (WindowId, TabId) {
    let outcome = store
        .dispatch(Action::OpenWindow {
            kind,
            profile: None,
            url: Some("https://page.example/".into()),
            frame: None,
        })
        .expect("a window");
    let window = outcome.window.expect("its id");
    let tab = store
        .snapshot()
        .active_tab(window.as_str())
        .map(|t| t.id.clone())
        .expect("its tab");
    (window, tab)
}

fn new_tab(store: &ardia_state::BrowserStore, window: &WindowId, url: &str) -> TabId {
    store
        .dispatch(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some(url.into()),
                ..NewTab::default()
            },
        })
        .expect("a tab")
        .tab
        .expect("its id")
}

#[test]
fn gestures_start_only_on_a_tab_of_a_browser_or_little_ardia_window_with_no_peek() {
    let store = store();
    let (main, tab) = open_window(&store, WindowKind::Main);
    let (little, little_tab) = open_window(&store, WindowKind::LittleArdia);
    let state = store.snapshot();
    assert!(admits(&state, &main, &tab));
    assert!(admits(&state, &little, &little_tab));
    assert!(
        !admits(&state, &main, &little_tab),
        "a tab of another window"
    );
    assert!(!admits(&state, &main, &TabId::new("gone")));
    assert!(!admits(&state, &WindowId::new("gone"), &tab));
    store
        .dispatch(Action::OpenPeek {
            window: main.clone(),
            url: "https://peek.example/".into(),
            source: Some(tab.clone()),
        })
        .expect("a peek");
    let state = store.snapshot();
    let peek = state
        .window(main.as_str())
        .and_then(|w| w.chrome.peek.as_ref())
        .map(|p| p.tab_id.clone())
        .expect("the peek's tab");
    assert!(!admits(&state, &main, &peek), "never over a Peek card");
    assert!(
        !admits(&state, &main, &tab),
        "nor over the page a Peek card covers"
    );
}

#[test]
fn little_ardia_keeps_its_own_routing_and_turns_off_tab_switching() {
    let store = store();
    let (little, tab) = open_window(&store, WindowKind::LittleArdia);
    let state = store.snapshot();
    for command in ["back", "forward", "reload", "closeTab", "reopenClosedTab"] {
        assert_eq!(
            route(&state, &little, &tab, command),
            Route::Little,
            "{command}"
        );
    }
    for command in ["nextTab", "previousTab", "newTab"] {
        assert_eq!(
            route(&state, &little, &tab, command),
            Route::Drop,
            "{command}"
        );
    }
}

#[test]
fn a_regular_window_selects_the_pane_drawn_on_and_aims_tab_commands_at_its_tab() {
    let store = store();
    let (window, left) = open_window(&store, WindowKind::Main);
    let right = new_tab(&store, &window, "https://right.example/");
    let lone = new_tab(&store, &window, "https://lone.example/");
    store
        .dispatch(Action::SplitTabs {
            tabs: vec![left.clone(), right.clone()],
            orientation: Orientation::Horizontal,
        })
        .expect("a split");
    store
        .dispatch(Action::ActivateTab { tab: left.clone() })
        .expect("left active");
    let state = store.snapshot();
    assert_eq!(
        route(&state, &window, &right, "closeTab"),
        Route::Regular {
            activate: true,
            targeted: true
        }
    );
    assert_eq!(
        route(&state, &window, &left, "back"),
        Route::Regular {
            activate: false,
            targeted: true
        }
    );
    assert_eq!(
        route(&state, &window, &right, "newTab"),
        Route::Regular {
            activate: true,
            targeted: false
        }
    );
    assert_eq!(
        route(&state, &window, &lone, "reload"),
        Route::Regular {
            activate: false,
            targeted: true
        },
        "a tab outside the split is never selected as a pane"
    );
    let (other, _) = open_window(&store, WindowKind::Main);
    store
        .dispatch(Action::MoveTab {
            tab: lone.clone(),
            window: other,
            index: 0,
        })
        .expect("moved");
    let state = store.snapshot();
    assert_eq!(
        route(&state, &window, &lone, "reload"),
        Route::Drop,
        "the tab moved to another window"
    );
    assert_eq!(
        route(&state, &window, &TabId::new("closed"), "back"),
        Route::Drop
    );
    assert_eq!(
        route(&state, &WindowId::new("gone"), &left, "back"),
        Route::Drop
    );
}

struct App {
    app: Arc<AppCoordinator>,
    engine: Arc<MockBrowserEngine>,
}

impl App {
    fn new() -> App {
        let engine = Arc::new(MockBrowserEngine::started());
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(store(), shared, crate::CoordinatorConfig::default());
        app.set_waker(|| {});
        app.start();
        let made = App { app, engine };
        made.pump();
        made
    }

    fn pump(&self) {
        for _ in 0..12 {
            self.app.poll_parked();
            if self.app.pump().rounds == 0 && self.app.poll_parked() == 0 {
                break;
            }
        }
    }

    fn open(&self, window: &WindowId, url: &str) -> TabId {
        let tab = new_tab(self.app.store(), window, url);
        self.pump();
        tab
    }
}

fn action(command: &str) -> GestureAction {
    strokes::ACTIONS
        .iter()
        .map(|(_, action)| *action)
        .find(|action| action.command == command)
        .expect("a gesture action")
}

#[test]
fn close_tab_closes_only_the_pane_drawn_on_never_the_sidebar_selection_and_counts_once() {
    let started = crate::telemetry::test_client::start_isolated(true);
    let app = App::new();
    let window = app.app.store().snapshot().window_order[0].clone();
    let left = app.open(&window, "https://left.example/");
    let right = app.open(&window, "https://right.example/");
    let picked = app.open(&window, "https://picked.example/");
    app.app
        .dispatch_action(Action::SplitTabs {
            tabs: vec![left.clone(), right.clone()],
            orientation: Orientation::Horizontal,
        })
        .unwrap();
    app.app
        .dispatch_action(Action::ActivateTab { tab: left.clone() })
        .unwrap();
    app.app
        .dispatch_action(Action::SelectTabs {
            window: window.clone(),
            tabs: vec![left.clone(), picked.clone()],
        })
        .unwrap();
    app.pump();
    let drawn_on = Site {
        window,
        tab: right.clone(),
        page: 1,
    };
    assert!(app.app.run_mouse_gesture(&drawn_on, action("closeTab")));
    app.pump();
    let state = app.app.store().snapshot();
    assert!(
        state.tab(right.as_str()).is_none(),
        "the pane drawn on closed"
    );
    assert!(state.tab(left.as_str()).is_some(), "the selection stayed");
    assert!(state.tab(picked.as_str()).is_some(), "the selection stayed");
    let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
    assert!(started.client.is_sharing());
    assert_eq!(
        counts
            .get("mouse_gesture_runs_close_tab")
            .and_then(|v| v.as_u64()),
        Some(1)
    );
    assert!(
        !app.app.run_mouse_gesture(&drawn_on, action("closeTab")),
        "a gesture whose tab closed is dropped"
    );
    let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
    assert_eq!(
        counts
            .get("mouse_gesture_runs_close_tab")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        0,
        "a dropped gesture isn't counted"
    );
}

#[test]
fn reload_selects_the_inactive_pane_and_reloads_that_page() {
    let app = App::new();
    let window = app.app.store().snapshot().window_order[0].clone();
    let left = app.open(&window, "https://left.example/");
    let right = app.open(&window, "https://right.example/");
    app.app
        .dispatch_action(Action::SplitTabs {
            tabs: vec![left.clone(), right.clone()],
            orientation: Orientation::Horizontal,
        })
        .unwrap();
    app.app
        .dispatch_action(Action::ActivateTab { tab: left })
        .unwrap();
    app.pump();
    let right_engine = app.app.engine_tab(&right).expect("right is live");
    app.engine.take_calls();
    let drawn_on = Site {
        window: window.clone(),
        tab: right.clone(),
        page: 1,
    };
    assert!(app.app.run_mouse_gesture(&drawn_on, action("reload")));
    app.pump();
    let state = app.app.store().snapshot();
    assert_eq!(
        state.active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(right),
        "the pane drawn on is selected first, as a left press does"
    );
    let reloads: Vec<_> = app
        .engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Tab(tab, TabCommand::Reload) => Some(tab),
            _ => None,
        })
        .collect();
    assert_eq!(reloads, vec![right_engine]);
}

#[test]
fn the_daily_settings_snapshot_carries_the_setting() {
    let on = ardia_state::settings::Settings {
        mouse_gestures: true,
        ..ardia_state::settings::Settings::default()
    };
    let props = crate::telemetry_snapshot::settings_props(&on);
    assert_eq!(props["setting_mouseGestures"], "true");
    assert_eq!(props["default_mouseGestures"], "false");
}

#[test]
fn the_setting_is_off_by_default_synced_and_a_config_file_key() {
    let settings = ardia_state::settings::Settings::default();
    assert!(!settings.mouse_gestures);
    let info = ardia_state::settings::SETTINGS
        .iter()
        .find(|info| info.key == "mouseGestures")
        .expect("listed");
    assert!(info.synced, "mouseGestures syncs");
    assert!(info.config_file, "config.json can set it");
    assert!(crate::plugins::defaults::CONFIG_SETTING_KEYS.contains(&"mouseGestures"));
}

#[test]
fn turning_the_setting_off_mid_gesture_cancels_it_even_if_it_comes_back_on() {
    let mut held = Tracker::default();
    held.press(1.0, Some(site("t")), origin(), origin(), true);
    assert!(
        held.cancel(),
        "turning the setting off cancels the held gesture"
    );
    assert_eq!(
        held.release(1.5, origin(), true, |_, _| true),
        Release::Cancelled,
        "turning it back on before the release doesn't revive the gesture"
    );
    assert_eq!(held.outcome(), &Outcome::Cancelled);
    assert!(!held.cancel(), "nothing is left to cancel");
}

#[test]
fn shutting_down_drops_a_gesture_still_held_and_any_replay_waiting() {
    let mut held = Tracker::default();
    held.press(1.0, Some(site("t")), origin(), origin(), false);
    assert_eq!(
        held.release(1.1, origin(), true, |_, _| true),
        Release::Replay
    );
    assert_eq!(
        held.queued_replays(),
        2,
        "a plain right-click waits to be handed back"
    );
    held.press(1.2, Some(site("t")), origin(), origin(), false);
    assert!(held.is_tracking());
    held.clear();
    assert!(!held.is_tracking());
    assert_eq!(held.queued_replays(), 0);
    assert_eq!(
        held.release(1.2, origin(), true, |_, _| true),
        Release::Pass,
        "a release after shutdown belongs to nothing"
    );
}

#[test]
fn a_replay_older_than_a_second_never_slips_through() {
    let mut tracker = Tracker::default();
    tracker.press(1.0, Some(site("t")), origin(), origin(), false);
    assert_eq!(
        tracker.release(1.1, origin(), true, |_, _| true),
        Release::Replay
    );
    assert!(
        !tracker.lets_through(Kind::Up, 5.0),
        "a different event long after the pair drops it"
    );
    assert!(!tracker.lets_through(Kind::Down, 1.0));
    assert_eq!(tracker.queued_replays(), 0);
}

fn little_ardia(app: &App) -> (WindowId, TabId) {
    let (window, tab) = open_window(app.app.store(), WindowKind::LittleArdia);
    app.pump();
    (window, tab)
}

#[test]
fn new_tab_drawn_in_little_ardia_runs_nothing_as_its_key_does() {
    let app = App::new();
    let main = app.app.store().snapshot().window_order[0].clone();
    let before = app.app.store().snapshot().tabs.len();
    let (little, tab) = little_ardia(&app);
    let drawn_on = Site {
        window: little.clone(),
        tab,
        page: 1,
    };
    assert!(!app.app.run_mouse_gesture(&drawn_on, action("newTab")));
    app.pump();
    let state = app.app.store().snapshot();
    assert_eq!(
        state.tabs.len(),
        before + 1,
        "only Little Ardia's own page was added"
    );
    assert_eq!(
        state.window(little.as_str()).map(|w| w.tab_ids.len()),
        Some(1)
    );
    assert!(state.window(main.as_str()).is_some());
}

#[test]
fn reopen_closed_tab_with_nothing_closed_is_not_counted_as_run() {
    let app = App::new();
    let window = app.app.store().snapshot().window_order[0].clone();
    let tab = app.open(&window, "https://only.example/");
    let drawn_on = Site {
        window,
        tab,
        page: 1,
    };
    assert!(
        !app.app
            .run_mouse_gesture(&drawn_on, action("reopenClosedTab"))
    );
}

#[test]
fn reopen_closed_tab_drawn_in_little_ardia_reopens_the_last_closed_tab() {
    let app = App::new();
    let main = app.app.store().snapshot().window_order[0].clone();
    let gone = app.open(&main, "https://gone.example/");
    app.app
        .dispatch_action(Action::CloseTabs {
            tabs: vec![gone],
            last_closes_window: false,
        })
        .unwrap();
    app.pump();
    let open_before = app.app.store().snapshot().tabs.len();
    let (little, tab) = little_ardia(&app);
    let drawn_on = Site {
        window: little,
        tab,
        page: 1,
    };
    assert!(
        app.app
            .run_mouse_gesture(&drawn_on, action("reopenClosedTab"))
    );
    app.pump();
    let state = app.app.store().snapshot();
    assert_eq!(
        state.tabs.len(),
        open_before + 2,
        "Little Ardia's page and the reopened tab"
    );
    assert!(
        state
            .tabs
            .values()
            .any(|t| t.url == "https://gone.example/"),
        "the closed page is back"
    );
}

#[test]
fn back_drawn_in_little_ardia_goes_back_on_the_page_drawn_on() {
    let app = App::new();
    let (little, tab) = little_ardia(&app);
    let engine_tab = app
        .app
        .engine_tab(&tab)
        .expect("Little Ardia's page is live");
    app.engine.take_calls();
    let drawn_on = Site {
        window: little,
        tab,
        page: 1,
    };
    assert!(app.app.run_mouse_gesture(&drawn_on, action("back")));
    app.pump();
    let backs: Vec<_> = app
        .engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Tab(tab, TabCommand::GoBack) => Some(tab),
            _ => None,
        })
        .collect();
    assert_eq!(backs, vec![engine_tab]);
}

#[test]
fn a_little_ardia_gesture_whose_window_closed_runs_nothing() {
    let app = App::new();
    let (little, tab) = little_ardia(&app);
    app.app
        .dispatch_action(Action::CloseWindow {
            window: little.clone(),
        })
        .unwrap();
    app.pump();
    let drawn_on = Site {
        window: little,
        tab,
        page: 1,
    };
    assert!(!app.app.run_mouse_gesture(&drawn_on, action("back")));
}

#[derive(Clone, Copy, Debug)]
enum Move {
    PressOnPage,
    PressOffPage,
    Drag,
    Release { enabled: bool, there: bool },
    Cancel,
    Clear,
    Watch { held: bool },
}

const MOVES: [Move; 10] = [
    Move::PressOnPage,
    Move::PressOffPage,
    Move::Drag,
    Move::Release {
        enabled: true,
        there: true,
    },
    Move::Release {
        enabled: false,
        there: true,
    },
    Move::Release {
        enabled: true,
        there: false,
    },
    Move::Cancel,
    Move::Clear,
    Move::Watch { held: false },
    Move::Watch { held: true },
];

#[test]
fn every_gesture_sequence_up_to_five_moves_ends_or_abandons_its_press() {
    for code in 0..MOVES.len().pow(5) {
        let mut rest = code;
        let moves: [Move; 5] = std::array::from_fn(|_| {
            let found = MOVES[rest % MOVES.len()];
            rest /= MOVES.len();
            found
        });
        let mut tracker = Tracker::default();
        let mut tracking = false;
        let mut cancelled = false;
        let mut released_since: Option<f64> = None;
        let mut x = origin().x;
        for (step, found) in moves.into_iter().enumerate() {
            let now = step as f64;
            match found {
                Move::PressOnPage | Move::PressOffPage => {
                    let on_page = matches!(found, Move::PressOnPage);
                    x = origin().x;
                    let verdict =
                        tracker.press(now, on_page.then(|| site("t")), origin(), origin(), false);
                    assert_eq!(verdict == Verdict::Pass, !on_page, "{moves:?}");
                    tracking = on_page;
                    cancelled = false;
                    released_since = None;
                }
                Move::Drag => {
                    x -= 60.0;
                    let verdict = tracker.drag(Point::new(x, origin().y));
                    assert_eq!(verdict == Verdict::Pass, !tracking, "{moves:?}");
                    if tracking && cancelled {
                        assert_eq!(verdict, Verdict::Swallow, "{moves:?}");
                    }
                }
                Move::Release { enabled, there } => {
                    let release =
                        tracker.release(now, Point::new(x, origin().y), enabled, |_, _| there);
                    let expected_pass = !tracking;
                    assert_eq!(release == Release::Pass, expected_pass, "{moves:?}");
                    if tracking && (cancelled || !enabled) {
                        assert_eq!(release, Release::Cancelled, "{moves:?}");
                    } else if tracking && !there {
                        assert_eq!(release, Release::PageGone, "{moves:?}");
                    }
                    tracking = false;
                }
                Move::Cancel => {
                    assert_eq!(tracker.cancel(), tracking && !cancelled, "{moves:?}");
                    cancelled |= tracking;
                }
                Move::Clear => {
                    tracker.clear();
                    tracking = false;
                    assert_eq!(tracker.queued_replays(), 0);
                }
                Move::Watch { held } => {
                    let abandoned = tracker.watch(now, held);
                    let expected = tracking
                        && !held
                        && released_since.is_some_and(|since| now - since > LOST_RELEASE_SECONDS);
                    assert_eq!(abandoned, expected, "{moves:?}");
                    if tracking {
                        released_since = match (held, released_since) {
                            (true, _) => None,
                            (false, None) => Some(now),
                            (false, since) => since,
                        };
                    }
                    if abandoned {
                        tracking = false;
                        assert_eq!(tracker.outcome(), &Outcome::Abandoned);
                    }
                }
            }
            assert_eq!(tracker.is_tracking(), tracking, "{moves:?} at {step}");
            assert!(tracker.queued_replays() <= 2);
        }
    }
}
