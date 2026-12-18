use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::Instant;

use ardia_state::WindowId;

#[cfg(target_os = "macos")]
#[path = "little_handoff/macos.rs"]
pub(crate) mod mac;
pub mod recent;

#[cfg(target_os = "macos")]
pub(crate) use mac::activate as activate_other_app;

pub const IGNORED_SCHEMES: [&str; 4] = ["http", "https", "file", "x-apple.systempreferences"];
pub const ACTIVATION_WINDOW_SECONDS: f64 = 3.0;
pub const CLOSE_RETURN_SECONDS: f64 = 1.5;

pub fn is_app_link(url: &str) -> bool {
    let Some((scheme, _)) = url.split_once(':') else {
        return false;
    };
    let valid = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    valid
        && !IGNORED_SCHEMES
            .iter()
            .any(|ignored| scheme.eq_ignore_ascii_case(ignored))
}

static DEPARTURES: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkReturn {
    pub bundle: String,
    pub pid: Option<i32>,
    departures: u64,
}

impl LinkReturn {
    pub fn new(bundle: String) -> Self {
        Self::of(bundle, None)
    }

    pub fn of(bundle: String, pid: Option<i32>) -> Self {
        Self {
            bundle,
            pid,
            departures: DEPARTURES.load(AtomicOrdering::Acquire),
        }
    }

    pub fn still_armed(&self) -> bool {
        self.departures == DEPARTURES.load(AtomicOrdering::Acquire)
    }
}

pub fn note_departure() {
    DEPARTURES.fetch_add(1, AtomicOrdering::AcqRel);
}

#[derive(Debug, PartialEq, Eq)]
pub enum Closed<A> {
    Kept,
    ReturnTo(A),
}

#[derive(Debug)]
pub struct Returns<A> {
    apps: HashMap<WindowId, A>,
    asked: HashMap<WindowId, (bool, Instant)>,
}

impl<A> Default for Returns<A> {
    fn default() -> Self {
        Self {
            apps: HashMap::new(),
            asked: HashMap::new(),
        }
    }
}

impl<A> Returns<A> {
    pub fn opened(&mut self, window: &WindowId, came_from: Option<A>) {
        self.asked.remove(window);
        match came_from {
            Some(app) => {
                self.apps.insert(window.clone(), app);
            }
            None => {
                self.apps.remove(window);
            }
        }
    }

    pub fn has_return(&self, window: &WindowId) -> bool {
        self.apps.contains_key(window)
    }

    pub fn close_asked(&mut self, window: &WindowId, key: bool, at: Instant) {
        if self.apps.contains_key(window) {
            self.asked.entry(window.clone()).or_insert((key, at));
        }
    }

    pub fn close_cancelled(&mut self, window: &WindowId) {
        self.asked.remove(window);
    }

    pub fn closed(&mut self, window: &WindowId, at: Instant) -> Closed<A> {
        let asked = self.asked.remove(window);
        let app = self.apps.remove(window);
        match (asked, app) {
            (Some((true, asked_at)), Some(app))
                if at.saturating_duration_since(asked_at).as_secs_f64() < CLOSE_RETURN_SECONDS =>
            {
                Closed::ReturnTo(app)
            }
            _ => Closed::Kept,
        }
    }

    pub fn disarm(&mut self, window: &WindowId) {
        self.apps.remove(window);
        self.asked.remove(window);
    }

    pub fn left_ardia(&mut self) -> usize {
        let dropped = self.apps.len();
        self.apps.clear();
        self.asked.clear();
        dropped
    }
}

#[derive(Default)]
struct Pending {
    link_opens: HashMap<WindowId, Option<LinkReturn>>,
    summons: HashSet<WindowId>,
}

thread_local! {
    static PENDING: RefCell<Pending> = RefCell::new(Pending::default());
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opening {
    pub from_link: bool,
    pub summoned: bool,
    pub return_to: Option<LinkReturn>,
}

pub fn link_opened(window: &WindowId, return_to: Option<LinkReturn>) {
    PENDING.with(|p| p.borrow_mut().link_opens.insert(window.clone(), return_to));
}

pub fn summon_opened(window: &WindowId) {
    PENDING.with(|p| p.borrow_mut().summons.insert(window.clone()));
}

pub fn forget_opening(window: &WindowId) {
    PENDING.with(|p| {
        let mut pending = p.borrow_mut();
        pending.link_opens.remove(window);
        pending.summons.remove(window);
    });
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn opens_link_over_other_spaces(window: &WindowId, background: bool) -> bool {
    !background && PENDING.with(|p| p.borrow().link_opens.contains_key(window))
}

pub fn take_opening(window: &WindowId) -> Opening {
    PENDING.with(|p| {
        let mut pending = p.borrow_mut();
        let link = pending.link_opens.remove(window);
        let summoned = pending.summons.remove(window) && link.is_none();
        Opening {
            from_link: link.is_some(),
            summoned,
            return_to: link.flatten(),
        }
    })
}

pub fn install(coordinator: &std::sync::Arc<crate::coordinator::AppCoordinator>) {
    crate::host_window::handoff_install(coordinator);
}

pub fn app_for_link(sent_by: Option<&str>) -> Option<LinkReturn> {
    crate::host_window::caller_app_for_link(sent_by).map(|app| LinkReturn::of(app.id, app.pid))
}

pub fn opened(window: &WindowId, link_from: Option<&LinkReturn>) {
    crate::host_window::handoff_opened(window, link_from);
}

pub fn close_asked(coordinator: &crate::coordinator::AppCoordinator, window: &WindowId) {
    crate::host_window::handoff_close_asked(coordinator, window);
}

pub fn close_cancelled(window: &WindowId) {
    crate::host_window::handoff_close_cancelled(window);
}

pub fn closed(window: &WindowId) {
    forget_opening(window);
    crate::host_window::handoff_closed(window);
}

pub fn promoted(window: &WindowId) {
    forget_opening(window);
    crate::host_window::handoff_disarm(window);
}

pub fn engine_close_asked(
    coordinator: &crate::coordinator::AppCoordinator,
    engine_window: ardia_engine::EngineWindowId,
) {
    let Some(window) = coordinator
        .bridge
        .try_lock()
        .and_then(|bridge| bridge.windows.by_right(&engine_window).cloned())
    else {
        return;
    };
    close_asked(coordinator, &window);
}

pub fn app_link_opened_from(tab: Option<ardia_state::TabId>) {
    crate::host_window::handoff_app_link_opened_from(tab);
}

impl crate::coordinator::AppCoordinator {
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn close_little_ardia_for_app_link(&self, window: &WindowId) {
        let little = self
            .store()
            .snapshot()
            .window(window.as_str())
            .is_some_and(|w| w.kind == ardia_state::windows::WindowKind::LittleArdia);
        let closing = self.engine_window(window).is_some_and(|engine_window| {
            self.bridge
                .lock()
                .closing_windows
                .contains_key(&engine_window)
        });
        if !little || closing {
            return;
        }
        log::info!("a page in Little Ardia opened another app, so its window closes");
        ardia_telemetry::counts::count("little_ardia_app_link_closes");
        ardia_ui::UiHost::request_window_close(self, window.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(name: &str) -> WindowId {
        WindowId::new(name)
    }

    fn t0() -> Instant {
        thread_local! {
            static START: Instant = Instant::now();
        }
        START.with(|start| *start)
    }

    #[test]
    fn a_way_back_captured_before_the_user_left_ardia_is_dropped() {
        let captured = LinkReturn::new("com.apple.mail".into());
        assert!(captured.still_armed());
        note_departure();
        assert!(
            !captured.still_armed(),
            "the user left while the opening waited"
        );
        assert!(LinkReturn::new("com.apple.mail".into()).still_armed());
    }

    #[test]
    fn a_close_that_takes_longer_than_a_moment_stays_in_ardia() {
        let mut returns = Returns::default();
        returns.opened(&id("w1"), Some("mail"));
        returns.close_asked(&id("w1"), true, t0());
        let later = t0() + std::time::Duration::from_secs_f64(CLOSE_RETURN_SECONDS + 0.1);
        assert_eq!(
            returns.closed(&id("w1"), later),
            Closed::Kept,
            "a page asked before leaving"
        );
    }

    #[test]
    fn app_links_are_every_scheme_but_web_files_and_system_settings() {
        for url in [
            "zoommtg://zoom.us/join?confno=1",
            "slack://open",
            "mailto:a@b.c",
            "tel:+15551234",
            "x-apple.systempreferences2:foo",
        ] {
            assert!(is_app_link(url), "{url}");
        }
        for url in [
            "https://ardia.dev",
            "HTTP://ardia.dev",
            "file:///tmp/a.html",
            "x-apple.systempreferences:com.apple.preference",
            "not a link",
            "",
            "1abc:foo",
        ] {
            assert!(!is_app_link(url), "{url}");
        }
    }

    #[test]
    fn closing_a_key_little_ardia_returns_to_the_app_it_came_from() {
        let mut returns = Returns::default();
        returns.opened(&id("w1"), Some("mail"));
        returns.close_asked(&id("w1"), true, t0());
        assert_eq!(returns.closed(&id("w1"), t0()), Closed::ReturnTo("mail"));
        assert_eq!(returns.closed(&id("w1"), t0()), Closed::Kept, "only once");
    }

    #[test]
    fn a_window_closed_while_another_window_was_key_stays_in_ardia() {
        let mut returns = Returns::default();
        returns.opened(&id("w1"), Some("mail"));
        returns.close_asked(&id("w1"), false, t0());
        assert_eq!(returns.closed(&id("w1"), t0()), Closed::Kept);
    }

    #[test]
    fn a_window_that_vanished_without_a_close_forgets_its_app() {
        let mut returns = Returns::default();
        returns.opened(&id("w1"), Some("mail"));
        assert_eq!(
            returns.closed(&id("w1"), t0()),
            Closed::Kept,
            "Open in Ardia moved its tab"
        );
        assert!(!returns.has_return(&id("w1")));
    }

    #[test]
    fn the_first_ask_decides_and_a_cancelled_close_asks_again() {
        let mut returns = Returns::default();
        returns.opened(&id("w1"), Some("mail"));
        returns.close_asked(&id("w1"), true, t0());
        returns.close_asked(&id("w1"), false, t0());
        assert_eq!(returns.closed(&id("w1"), t0()), Closed::ReturnTo("mail"));

        returns.opened(&id("w2"), Some("notes"));
        returns.close_asked(&id("w2"), true, t0());
        returns.close_cancelled(&id("w2"));
        returns.close_asked(&id("w2"), false, t0());
        assert_eq!(returns.closed(&id("w2"), t0()), Closed::Kept);
    }

    #[test]
    fn a_window_opened_from_ardia_itself_has_no_way_back() {
        let mut returns: Returns<&str> = Returns::default();
        returns.opened(&id("w1"), None);
        returns.close_asked(&id("w1"), true, t0());
        assert_eq!(returns.closed(&id("w1"), t0()), Closed::Kept);
    }

    #[test]
    fn an_app_link_from_the_window_ends_its_way_back() {
        let mut returns = Returns::default();
        returns.opened(&id("w1"), Some("mail"));
        returns.disarm(&id("w1"));
        returns.close_asked(&id("w1"), true, t0());
        assert_eq!(returns.closed(&id("w1"), t0()), Closed::Kept);
    }

    #[test]
    fn promotion_disarms_an_already_asked_return_without_affecting_other_windows() {
        let mut returns = Returns::default();
        let little = id("little");
        let other = id("other");
        returns.opened(&little, Some("mail"));
        returns.opened(&other, Some("chat"));
        returns.close_asked(&little, true, t0());
        returns.close_asked(&other, true, t0());

        returns.disarm(&little);

        assert!(!returns.has_return(&little));
        assert_eq!(returns.closed(&little, t0()), Closed::Kept);
        assert_eq!(returns.closed(&other, t0()), Closed::ReturnTo("chat"));
    }

    #[test]
    fn leaving_ardia_drops_every_way_back_and_counts_them() {
        let mut returns = Returns::default();
        returns.opened(&id("w1"), Some("mail"));
        returns.opened(&id("w2"), Some("notes"));
        returns.opened(&id("w3"), None);
        returns.close_asked(&id("w1"), true, t0());
        assert_eq!(returns.left_ardia(), 2);
        assert_eq!(returns.closed(&id("w1"), t0()), Closed::Kept);
        assert_eq!(returns.left_ardia(), 0);
    }

    #[test]
    fn preparing_a_link_window_never_consumes_the_handoff_or_marks_a_shortcut() {
        link_opened(&id("link"), None);
        summon_opened(&id("shortcut"));
        assert!(opens_link_over_other_spaces(&id("link"), false));
        assert!(!opens_link_over_other_spaces(&id("link"), true));
        assert!(!opens_link_over_other_spaces(&id("shortcut"), false));
        assert!(take_opening(&id("link")).from_link);
        assert!(!opens_link_over_other_spaces(&id("link"), false));
        assert!(take_opening(&id("shortcut")).summoned);
    }

    #[test]
    fn a_link_or_shortcut_opening_is_taken_only_by_its_window() {
        let mail = LinkReturn::new("com.apple.mail".into());
        link_opened(&id("w1"), Some(mail.clone()));
        assert_eq!(
            take_opening(&id("w1")),
            Opening {
                from_link: true,
                summoned: false,
                return_to: Some(mail)
            }
        );
        assert!(!take_opening(&id("w1")).from_link);
        summon_opened(&id("w2"));
        assert!(!take_opening(&id("w3")).summoned);
        let opening = take_opening(&id("w2"));
        assert!(opening.summoned && !opening.from_link);
        assert!(!take_opening(&id("w2")).summoned, "a summon pairs once");
        summon_opened(&id("w4"));
        forget_opening(&id("w4"));
        assert!(!take_opening(&id("w4")).summoned);
    }

    #[test]
    fn app_link_closes_only_open_little_ardia_windows_across_platforms() {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::Action;
        use ardia_state::ids::IdGen;
        use ardia_state::windows::WindowKind;

        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "little-app-link",
        )));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = crate::coordinator::AppCoordinator::new(
            store,
            engine,
            crate::CoordinatorConfig::default(),
        );
        app.start();
        app.pump();
        let main = app.focused_window().expect("main window");
        let little = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::LittleArdia,
                profile: None,
                url: Some("https://meet.example/".into()),
                frame: None,
            })
            .expect("little opens")
            .window
            .expect("little id");
        app.pump();

        app.close_little_ardia_for_app_link(&main);
        app.pump();
        assert!(
            app.store().snapshot().window(main.as_str()).is_some(),
            "main windows stay open"
        );

        app.close_little_ardia_for_app_link(&little);
        app.pump();
        assert!(
            app.store().snapshot().window(little.as_str()).is_none(),
            "Little Ardia closes when its page hands off to another app"
        );
    }
}
