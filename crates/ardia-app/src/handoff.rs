use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use ardia_state::TabId;
use ardia_ui::host_data::HostTopics;
use ardia_ui::window::page_overlays::HandoffCard;
use futures::channel::oneshot;

use crate::coordinator::AppCoordinator;

pub const DEFAULT_SECONDS: u64 = 300;
pub const MAX_SECONDS: u64 = 600;
pub const HANDOFF_WAIT: std::time::Duration = std::time::Duration::from_secs(MAX_SECONDS + 10);
pub const MAX_PENDING: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Cancelled,
    Timeout,
    Closed,
}

impl Outcome {
    pub const fn word(self) -> &'static str {
        match self {
            Outcome::Done => "done",
            Outcome::Cancelled => "cancelled",
            Outcome::Timeout => "timeout",
            Outcome::Closed => "closed",
        }
    }
}

pub struct Pending {
    pub id: String,
    pub connection: u64,
    pub card: HandoffCard,
    pub reply: oneshot::Sender<Outcome>,
}

pub const NOTICE_ID: &str = "handoff:card";
pub const AGENT_ECHO: std::time::Duration = std::time::Duration::from_secs(1);
pub const CURSOR_FOR: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputStamp {
    pub at: std::time::Instant,
    pub seq: u64,
}

#[derive(Clone, Debug)]
pub struct AgentInput {
    pub connection: u64,
    pub at: Option<std::time::Instant>,
    pub seq: u64,
    pub point: Option<((i32, i32), std::time::Instant)>,
    pub point_seq: u64,
}

impl AgentInput {
    fn fresh(connection: u64, seq: u64) -> Self {
        Self {
            connection,
            at: None,
            seq,
            point: None,
            point_seq: 0,
        }
    }
}

#[derive(Default)]
pub struct HandoffBook {
    by_tab: HashMap<TabId, Pending>,
    noticed: Option<String>,
    noticed_asked: u64,
    notices_asked: u64,
    inputs: HashMap<TabId, AgentInput>,
    inputs_sent: u64,
}

impl HandoffBook {
    pub fn card(&self, tab: &TabId) -> Option<HandoffCard> {
        self.by_tab.get(tab).map(|pending| pending.card.clone())
    }

    pub fn held(&self, tab: &TabId) -> bool {
        self.by_tab.contains_key(tab)
    }

    pub fn room_for(&self, tab: &TabId) -> Result<(), &'static str> {
        if self.by_tab.contains_key(tab) {
            return Err("That tab is already handed to the person.");
        }
        if self.by_tab.len() >= MAX_PENDING {
            return Err(
                "The person already has the most tabs Ardia hands over at once; wait for one to end.",
            );
        }
        Ok(())
    }

    pub fn begin(&mut self, tab: TabId, pending: Pending) -> Result<(), &'static str> {
        self.room_for(&tab)?;
        self.by_tab.insert(tab, pending);
        Ok(())
    }

    pub fn take(&mut self, tab: &TabId, id: &str) -> Option<Pending> {
        if self.by_tab.get(tab).is_none_or(|pending| pending.id != id) {
            return None;
        }
        self.by_tab.remove(tab)
    }

    pub fn entries(&self) -> Vec<(TabId, String)> {
        self.by_tab
            .iter()
            .map(|(tab, pending)| (tab.clone(), pending.id.clone()))
            .collect()
    }

    pub fn take_connection(&mut self, connection: u64) -> Vec<Pending> {
        let all = std::mem::take(&mut self.by_tab);
        let (ended, kept): (Vec<_>, Vec<_>) = all
            .into_iter()
            .partition(|(_, pending)| pending.connection == connection);
        self.by_tab = kept.into_iter().collect();
        ended.into_iter().map(|(_, pending)| pending).collect()
    }

    pub fn clear(&mut self) -> Vec<Pending> {
        std::mem::take(&mut self.by_tab).into_values().collect()
    }

    pub fn collapse(&mut self, tab: &TabId, id: Option<&str>) -> bool {
        match self.by_tab.get_mut(tab) {
            Some(pending) if !pending.card.collapsed && id.is_none_or(|id| id == pending.id) => {
                pending.card.collapsed = true;
                true
            }
            _ => false,
        }
    }

    pub fn notice(&mut self, id: &str, asked: u64) {
        self.noticed = Some(id.to_owned());
        self.noticed_asked = asked;
    }

    pub fn noticed(&self, id: &str) -> bool {
        self.noticed.as_deref() == Some(id)
    }

    pub fn forget_notice(&mut self, id: &str) -> bool {
        if !self.noticed(id) {
            return false;
        }
        self.noticed = None;
        true
    }

    pub fn ask_notice(&mut self) -> u64 {
        self.notices_asked += 1;
        self.notices_asked
    }

    pub fn may_notice(&self, asked: u64) -> bool {
        self.noticed.is_none() || self.noticed_asked < asked
    }

    pub fn note_input(
        &mut self,
        tab: TabId,
        connection: u64,
        at: std::time::Instant,
    ) -> InputStamp {
        self.inputs_sent += 1;
        let stamp = InputStamp {
            at,
            seq: self.inputs_sent,
        };
        let mut input = self
            .inputs
            .get(&tab)
            .filter(|input| input.connection == connection)
            .cloned()
            .unwrap_or_else(|| AgentInput::fresh(connection, stamp.seq));
        input.at = Some(at);
        input.seq = stamp.seq;
        self.inputs.insert(tab, input);
        stamp
    }

    pub fn land_input(
        &mut self,
        tab: TabId,
        connection: u64,
        stamp: InputStamp,
        at: std::time::Instant,
        point: Option<(i32, i32)>,
    ) -> bool {
        let input = self
            .inputs
            .entry(tab)
            .or_insert_with(|| AgentInput::fresh(connection, stamp.seq));
        if input.connection != connection {
            if stamp.seq < input.seq.max(input.point_seq) {
                return false;
            }
            *input = AgentInput::fresh(connection, stamp.seq);
        }
        input.at = Some(at);
        input.seq = stamp.seq;
        match point {
            Some(point) if stamp.seq >= input.point_seq => {
                input.point = Some((point, at));
                input.point_seq = stamp.seq;
                true
            }
            _ => false,
        }
    }

    pub fn input(&self, tab: &TabId) -> Option<&AgentInput> {
        self.inputs.get(tab)
    }

    pub fn clear_input(&mut self, connection: u64, tab: &TabId, stamp: InputStamp) -> bool {
        let Some(input) = self.inputs.get_mut(tab) else {
            return false;
        };
        if input.connection != connection || input.seq != stamp.seq {
            return false;
        }
        input.at = None;
        if input.point.is_none() {
            self.inputs.remove(tab);
        }
        true
    }

    pub fn has_inputs(&self) -> bool {
        !self.inputs.is_empty()
    }

    pub fn forget_inputs_where(&mut self, gone: impl Fn(&TabId) -> bool) {
        self.inputs.retain(|tab, _| !gone(tab));
    }

    pub fn forget_inputs_of(&mut self, connection: u64) -> bool {
        let before = self.inputs.len();
        self.inputs
            .retain(|_, input| input.connection != connection);
        before != self.inputs.len()
    }
}

pub(crate) fn site_of(url: &str) -> String {
    let host = ardia_state::omnibox::url::host_of(url);
    if host.is_empty() {
        "this page".to_owned()
    } else {
        host
    }
}

static NEXT: AtomicU64 = AtomicU64::new(1);

pub fn next_id() -> String {
    format!("handoff-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

impl AppCoordinator {
    pub fn handoff_card(&self, tab: &TabId) -> Option<HandoffCard> {
        self.page_overlay_of(tab).handoff
    }

    pub fn handoff_held(&self, tab: &TabId) -> bool {
        self.bridge.lock().handoffs.held(tab)
    }

    pub(crate) fn handoff_room(&self, tab: &TabId) -> Result<(), &'static str> {
        self.bridge.lock().handoffs.room_for(tab)
    }

    pub(crate) fn begin_handoff(&self, tab: TabId, pending: Pending) -> Result<(), &'static str> {
        let id = pending.id.clone();
        self.bridge.lock().handoffs.begin(tab.clone(), pending)?;
        ardia_telemetry::counts::count("cli_handoffs");
        self.signal.emit(HostTopics::PAGE);
        if self.store().snapshot().tab(tab.as_str()).is_none() {
            self.end_handoff(&tab, &id, Outcome::Closed);
        }
        Ok(())
    }

    pub(crate) fn take_over_handoff_now(&self, tab: &TabId, id: &str) {
        if self.bridge.lock().handoffs.collapse(tab, Some(id)) {
            ardia_telemetry::counts::count("cli_handoff_take_overs");
            self.signal.emit(HostTopics::PAGE);
        }
    }

    pub(crate) fn person_pressed_page(&self, tab: &TabId) {
        let now = self.clock_now();
        let collapsed = {
            let mut bridge = self.bridge.lock();
            let echo = bridge
                .handoffs
                .input(tab)
                .and_then(|input| input.at)
                .is_some_and(|at| now.saturating_duration_since(at) < AGENT_ECHO);
            !echo && bridge.handoffs.collapse(tab, None)
        };
        if collapsed {
            ardia_telemetry::counts::count("cli_handoff_page_collapses");
            self.signal.emit(HostTopics::PAGE);
        }
    }

    pub(crate) fn note_agent_input(&self, connection: u64, tab: TabId) -> InputStamp {
        let at = self.clock_now();
        self.bridge.lock().handoffs.note_input(tab, connection, at)
    }

    pub(crate) fn land_agent_input(
        &self,
        connection: u64,
        tab: TabId,
        stamp: InputStamp,
        point: Option<(i32, i32)>,
    ) {
        let at = self.clock_now();
        let drew = self
            .bridge
            .lock()
            .handoffs
            .land_input(tab, connection, stamp, at, point);
        if !drew {
            return;
        }
        self.signal.emit(HostTopics::PAGE);
        let weak = self.weak();
        self.spawn(async move {
            if crate::counted::sleep_under("ardia-agent-cursor-timer", CURSOR_FOR)
                .await
                .is_err()
            {
                return;
            }
            if let Some(c) = weak.upgrade() {
                c.signal.emit(HostTopics::PAGE);
            }
        });
    }

    pub(crate) fn clear_agent_input(&self, connection: u64, tab: &TabId, stamp: InputStamp) {
        if self
            .bridge
            .lock()
            .handoffs
            .clear_input(connection, tab, stamp)
        {
            self.signal.emit(HostTopics::PAGE);
        }
    }

    pub(crate) fn agent_cursor(&self, tab: &TabId) -> Option<(i32, i32)> {
        let now = self.clock_now();
        self.bridge
            .lock()
            .handoffs
            .input(tab)
            .and_then(|input| input.point)
            .filter(|(_, at)| now.saturating_duration_since(*at) < CURSOR_FOR)
            .map(|(point, _)| point)
    }

    pub(crate) fn forget_agent_inputs(&self, connection: u64) {
        if self.bridge.lock().handoffs.forget_inputs_of(connection) {
            self.signal.emit(HostTopics::PAGE);
        }
    }

    pub(crate) fn notice_handoff(&self, tab: &TabId, id: &str) {
        if self.config.background || self.person_sees_tab(tab) {
            return;
        }
        let asked = self.bridge.lock().handoffs.ask_notice();
        let notifier = self.web_notifier();
        let weak = self.weak();
        let tab = tab.clone();
        let id = id.to_owned();
        notifier.allows_posts(Box::new(move |allowed| {
            if !allowed {
                ardia_telemetry::counts::count("cli_handoff_notices_blocked");
                return;
            }
            let Some(c) = weak.upgrade() else {
                return;
            };
            c.post(move |c| c.post_handoff_notice(&tab, &id, asked));
        }));
    }

    fn person_sees_tab(&self, tab: &TabId) -> bool {
        let Some(window) = self
            .store()
            .snapshot()
            .tab(tab.as_str())
            .map(|shown| shown.window_id.clone())
        else {
            return false;
        };
        let keyed = self.platform_window() == Some(window);
        keyed && (!ardia_platform::OsKind::current().is_mac() || self.web_notifier().app_active())
    }

    fn post_handoff_notice(&self, tab: &TabId, id: &str, asked: u64) {
        if !self.bridge.lock().handoffs.may_notice(asked) || self.person_sees_tab(tab) {
            return;
        }
        let Some(card) = self
            .bridge
            .lock()
            .handoffs
            .card(tab)
            .filter(|card| card.id == id)
        else {
            return;
        };
        let site = self
            .store()
            .snapshot()
            .tab(tab.as_str())
            .map(|shown| site_of(&shown.url))
            .unwrap_or(card.site);
        self.bridge.lock().handoffs.notice(id, asked);
        ardia_telemetry::counts::count("cli_handoff_notices");
        self.web_notifier()
            .post_rich(&crate::notifications::RichNotification {
                id: NOTICE_ID.to_owned(),
                title: format!("Your turn in {site}"),
                body: card.reason,
                dismissible: true,
                info: vec![
                    ("tabId".to_owned(), tab.to_string()),
                    ("handoff".to_owned(), id.to_owned()),
                ],
                ..Default::default()
            });
    }

    pub(crate) fn answer_handoff_now(&self, tab: &TabId, id: &str, done: bool) {
        self.end_handoff(
            tab,
            id,
            if done {
                Outcome::Done
            } else {
                Outcome::Cancelled
            },
        );
    }

    pub(crate) fn end_handoff(&self, tab: &TabId, id: &str, outcome: Outcome) {
        let taken = self.bridge.lock().handoffs.take(tab, id);
        if let Some(pending) = taken {
            self.finish_handoff(pending, outcome);
        }
    }

    pub(crate) fn end_closed_handoffs(&self) {
        let (held, inputs) = {
            let bridge = self.bridge.lock();
            (bridge.handoffs.entries(), bridge.handoffs.has_inputs())
        };
        if held.is_empty() && !inputs {
            return;
        }
        let state = self.store().snapshot();
        if inputs {
            self.bridge
                .lock()
                .handoffs
                .forget_inputs_where(|tab| state.tab(tab.as_str()).is_none());
        }
        for (tab, id) in held {
            if state.tab(tab.as_str()).is_none() {
                self.end_handoff(&tab, &id, Outcome::Closed);
            }
        }
    }

    pub(crate) fn end_handoffs_for(&self, connection: u64) {
        let taken = self.bridge.lock().handoffs.take_connection(connection);
        for pending in taken {
            self.finish_handoff(pending, Outcome::Closed);
        }
    }

    pub(crate) fn end_all_handoffs(&self) {
        let taken = self.bridge.lock().handoffs.clear();
        for pending in taken {
            self.finish_handoff(pending, Outcome::Closed);
        }
    }

    fn finish_handoff(&self, pending: Pending, outcome: Outcome) {
        if self.bridge.lock().handoffs.forget_notice(&pending.id) {
            self.web_notifier().remove(&[NOTICE_ID.to_owned()]);
        }
        ardia_telemetry::counts::count(match outcome {
            Outcome::Done => "cli_handoff_done",
            Outcome::Cancelled => "cli_handoff_cancelled",
            Outcome::Timeout => "cli_handoff_timeout",
            Outcome::Closed => "cli_handoff_closed",
        });
        self.signal.emit(HostTopics::PAGE);
        let _ = pending.reply.send(outcome);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(id: &str, connection: u64) -> Pending {
        let (reply, _answer) = oneshot::channel();
        Pending {
            id: id.into(),
            connection,
            card: HandoffCard {
                id: id.into(),
                site: "bank.example".into(),
                reason: "Solve the CAPTCHA".into(),
                hint: None,
                collapsed: false,
            },
            reply,
        }
    }

    #[test]
    fn one_tab_holds_one_handoff_and_an_answer_must_name_it() {
        let mut book = HandoffBook::default();
        let tab = TabId::new("t1");
        assert!(book.begin(tab.clone(), pending("a", 1)).is_ok());
        assert!(book.begin(tab.clone(), pending("b", 1)).is_err());
        assert!(book.take(&tab, "b").is_none(), "another id doesn't take it");
        assert_eq!(book.card(&tab).map(|card| card.id), Some("a".into()));
        assert!(book.take(&tab, "a").is_some());
        assert!(!book.held(&tab));
    }

    #[test]
    fn a_connection_ends_only_its_own_handoffs() {
        let mut book = HandoffBook::default();
        book.begin(TabId::new("a"), pending("a", 1)).unwrap();
        book.begin(TabId::new("b"), pending("b", 2)).unwrap();
        let ended = book.take_connection(1);
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].card.id, "a");
        assert!(book.held(&TabId::new("b")));
    }

    #[test]
    fn four_tabs_at_once_is_the_most() {
        let mut book = HandoffBook::default();
        for n in 0..MAX_PENDING {
            book.begin(TabId::new(format!("t{n}")), pending("a", 1))
                .unwrap();
        }
        assert!(
            book.begin(TabId::new("one-more"), pending("a", 1)).is_err(),
            "a fifth tab waits"
        );
    }

    #[test]
    fn a_tab_that_closed_before_its_handoff_began_answers_closed_at_once() {
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("handoff-gone"),
        ));
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        let gone = TabId::new("closed-before-the-handoff");
        let (reply, mut answer) = oneshot::channel();
        app.begin_handoff(
            gone.clone(),
            Pending {
                id: "late".into(),
                connection: 1,
                card: HandoffCard::default(),
                reply,
            },
        )
        .expect("the book had room");
        assert_eq!(answer.try_recv(), Ok(Some(Outcome::Closed)));
        assert!(!app.handoff_held(&gone), "no card is left behind");
    }

    #[test]
    fn take_over_and_a_page_press_fold_only_the_named_card_once() {
        let mut book = HandoffBook::default();
        let tab = TabId::new("t1");
        book.begin(tab.clone(), pending("a", 1)).unwrap();
        assert!(!book.collapse(&tab, Some("b")), "another id leaves it open");
        assert!(book.collapse(&tab, Some("a")));
        assert!(!book.collapse(&tab, None), "it folds once");
        assert!(book.card(&tab).is_some_and(|card| card.collapsed));
        assert!(!book.collapse(&TabId::new("other"), None));
    }

    #[test]
    fn a_connection_leaving_forgets_only_its_own_inputs() {
        let mut book = HandoffBook::default();
        let at = std::time::Instant::now();
        for (tab, connection) in [("a", 1), ("b", 2)] {
            let stamp = book.note_input(TabId::new(tab), connection, at);
            book.land_input(TabId::new(tab), connection, stamp, at, Some((1, 2)));
        }
        assert!(book.forget_inputs_of(1));
        assert!(!book.forget_inputs_of(1));
        assert!(book.input(&TabId::new("a")).is_none());
        assert!(book.input(&TabId::new("b")).is_some());
        book.forget_inputs_where(|tab| tab.as_str() == "b");
        assert!(!book.has_inputs(), "a closed tab's input goes with it");
    }

    #[test]
    fn a_later_input_keeps_the_last_point_and_a_refused_one_drops_only_its_echo() {
        let mut book = HandoffBook::default();
        let tab = TabId::new("a");
        let clicked = std::time::Instant::now();
        let click = book.note_input(tab.clone(), 1, clicked);
        assert!(book.land_input(tab.clone(), 1, click, clicked, Some((5, 6))));
        let typed = clicked + std::time::Duration::from_millis(300);
        let typing = book.note_input(tab.clone(), 1, typed);
        let input = book.input(&tab).expect("an input");
        assert_eq!(input.at, Some(typed));
        assert_eq!(
            input.point,
            Some(((5, 6), clicked)),
            "typing keeps the click's dot and its own time"
        );
        assert!(
            !book.clear_input(1, &tab, click),
            "an older stamp clears nothing"
        );
        assert!(book.clear_input(1, &tab, typing));
        let input = book.input(&tab).expect("the dot stays");
        assert_eq!(input.at, None, "a refused input is no echo");
        assert_eq!(input.point, Some(((5, 6), clicked)));
        let other = book.note_input(tab.clone(), 2, typed);
        assert_eq!(
            book.input(&tab).and_then(|input| input.point),
            None,
            "another connection's dot isn't kept"
        );
        assert!(book.clear_input(2, &tab, other));
        assert!(book.input(&tab).is_none());
    }

    #[test]
    fn a_late_reply_never_moves_the_dot_back_to_an_older_click() {
        let mut book = HandoffBook::default();
        let tab = TabId::new("a");
        let at = std::time::Instant::now();
        let first = book.note_input(tab.clone(), 1, at);
        let second = book.note_input(tab.clone(), 1, at);
        let later = at + std::time::Duration::from_millis(50);
        assert!(book.land_input(tab.clone(), 1, second, later, Some((90, 90))));
        assert!(
            !book.land_input(tab.clone(), 1, first, later, Some((10, 10))),
            "the first click answered last"
        );
        assert_eq!(
            book.input(&tab).and_then(|input| input.point),
            Some(((90, 90), later))
        );
    }

    #[test]
    fn an_older_notice_waits_only_while_a_newer_one_is_up() {
        let mut book = HandoffBook::default();
        let first = book.ask_notice();
        let second = book.ask_notice();
        assert!(book.may_notice(second));
        book.notice("b", second);
        assert!(
            !book.may_notice(first),
            "an older handoff's late answer never replaces the newer notice"
        );
        assert!(book.forget_notice("b"));
        assert!(
            book.may_notice(first),
            "once the newer handoff ends, the older one still waiting gets its notice"
        );
    }

    #[test]
    fn a_refused_newer_input_keeps_the_echo_of_an_older_one_that_landed() {
        let mut book = HandoffBook::default();
        let tab = TabId::new("a");
        let at = std::time::Instant::now();
        let first = book.note_input(tab.clone(), 1, at);
        let second = book.note_input(tab.clone(), 1, at);
        let landed = at + std::time::Duration::from_millis(40);
        book.land_input(tab.clone(), 1, first, landed, Some((3, 4)));
        assert!(
            !book.clear_input(1, &tab, second),
            "the echo now belongs to the click that landed"
        );
        assert_eq!(book.input(&tab).and_then(|input| input.at), Some(landed));
    }

    #[test]
    fn another_connections_late_reply_never_moves_the_dot_back() {
        let mut book = HandoffBook::default();
        let tab = TabId::new("a");
        let at = std::time::Instant::now();
        let older = book.note_input(tab.clone(), 1, at);
        let newer = book.note_input(tab.clone(), 2, at);
        assert!(book.land_input(tab.clone(), 2, newer, at, Some((50, 50))));
        assert!(!book.land_input(tab.clone(), 1, older, at, Some((5, 5))));
        let input = book.input(&tab).expect("an input");
        assert_eq!(input.connection, 2);
        assert_eq!(input.point, Some(((50, 50), at)));
    }

    #[test]
    fn clicking_the_handoff_notice_shows_its_tab_before_raising_the_app() {
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("handoff-notice"),
        ));
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        let window = app.focused_window().expect("a window");
        let open = |url: &str| {
            app.dispatch_action(ardia_state::Action::NewTab {
                window: window.clone(),
                tab: ardia_state::NewTab {
                    url: Some(url.into()),
                    ..ardia_state::NewTab::default()
                },
            })
            .expect("a tab opens")
            .tab
            .expect("its id")
        };
        let tab = open("https://bank.example/");
        let other = open("https://other.example/");
        app.dispatch_action(ardia_state::Action::ActivateTab { tab: other })
            .unwrap();
        app.begin_handoff(tab.clone(), pending("notice", 1))
            .expect("the tab is handed over");
        app.take_effects();
        let clicked = |id: &str| crate::notifications::NotificationResponse {
            id: id.into(),
            action: "click".into(),
            activation_token: Some("token".into()),
            info: vec![("tabId".into(), tab.to_string())],
        };
        assert!(app.handle_notification_response(&clicked(NOTICE_ID)));
        assert_eq!(
            app.store()
                .snapshot()
                .active_tab(window.as_str())
                .map(|shown| shown.id.clone()),
            Some(tab.clone()),
            "the handed tab is shown"
        );
        assert!(app.take_effects().iter().any(|effect| matches!(
            effect,
            crate::coordinator::ShellEffect::ActivateNotification { window: raised, .. } if *raised == window
        )));
        app.end_handoff(&tab, "notice", Outcome::Done);
        assert!(app.handle_notification_response(&clicked(NOTICE_ID)));
        assert!(
            !app.take_effects().iter().any(|effect| matches!(
                effect,
                crate::coordinator::ShellEffect::ActivateNotification { .. }
            )),
            "a notice for a finished handoff raises nothing"
        );
    }

    #[test]
    fn an_update_from_before_a_tab_existed_never_ends_its_handoff() {
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("handoff-stale"),
        ));
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        let before_the_tab = app.store().snapshot();
        let window = app.focused_window().expect("a window");
        let tab = app
            .dispatch_action(ardia_state::Action::NewTab {
                window,
                tab: ardia_state::NewTab {
                    url: Some("https://bank.example/".into()),
                    ..ardia_state::NewTab::default()
                },
            })
            .expect("a tab opens")
            .tab
            .expect("its id");
        let (reply, mut answer) = oneshot::channel();
        app.begin_handoff(
            tab.clone(),
            Pending {
                id: "fresh".into(),
                connection: 1,
                card: HandoffCard::default(),
                reply,
            },
        )
        .expect("the tab is handed over");
        app.note_store_update(&ardia_state::Update {
            revision: 0,
            changes: std::sync::Arc::new(ardia_state::ChangeSet {
                topics: ardia_state::Topics::TABS,
                tabs: Vec::new(),
                windows: Vec::new(),
                profiles: Vec::new(),
                history_deleted_profiles: Vec::new(),
                groups: Vec::new(),
                closed_cast_dialogs: Vec::new(),
                splits: Vec::new(),
                cosmetic_only: false,
                in_memory: false,
                page_details_only: false,
                progress_only: false,
                download_change: ardia_state::actions::DownloadChange::Rows,
            }),
            state: before_the_tab,
            stamp: None,
        });
        assert!(app.handoff_held(&tab), "a late update leaves the card");
        assert_eq!(answer.try_recv(), Ok(None), "and the caller keeps waiting");
    }

    #[cfg(target_os = "macos")]
    mod pressed {
        use std::sync::Arc;

        use ardia_state::actions::Action;
        use ardia_ui::{OpenWindowTarget, UiHost};
        use gpui::{AnyWindowHandle, TestAppContext, VisualTestContext};

        use super::*;

        fn settle(app: &AppCoordinator, cx: &mut TestAppContext) {
            for _ in 0..3 {
                app.pump();
                cx.run_until_parked();
            }
        }

        fn opened(cx: &mut TestAppContext) -> (Arc<AppCoordinator>, TabId, AnyWindowHandle) {
            cx.update(ardia_ui::bind_global_keybindings);
            let store = Arc::new(crate::test_fixtures::fresh_store(
                ardia_state::ids::IdGen::with_launch("handoff-card"),
            ));
            let engine: Arc<dyn ardia_engine::BrowserEngine> =
                Arc::new(ardia_engine::MockBrowserEngine::started());
            let app = AppCoordinator::new(
                store,
                engine,
                crate::CoordinatorConfig {
                    background: true,
                    scratch: true,
                    ..crate::CoordinatorConfig::default()
                },
            );
            app.start();
            app.pump();
            let window = app.focused_window().expect("a window");
            let tab = app
                .dispatch_action(Action::NewTab {
                    window: window.clone(),
                    tab: ardia_state::NewTab {
                        url: Some("https://bank.example/login".into()),
                        ..ardia_state::NewTab::default()
                    },
                })
                .expect("a page")
                .tab
                .expect("a tab");
            let host: Arc<dyn UiHost> = app.clone();
            let handle = cx
                .update(|cx| {
                    ardia_ui::open_browser_window(
                        host,
                        OpenWindowTarget {
                            window_id: window,
                            ..OpenWindowTarget::default()
                        },
                        cx,
                    )
                })
                .expect("the window opens");
            settle(&app, cx);
            (app, tab, handle)
        }

        fn press(
            app: &AppCoordinator,
            cx: &mut TestAppContext,
            handle: AnyWindowHandle,
            selector: &'static str,
        ) {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(200));
            settle(app, cx);
            let mut visual = VisualTestContext::from_window(handle, cx);
            visual.run_until_parked();
            let bounds = visual
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector} is on screen"));
            visual.simulate_click(bounds.center(), gpui::Modifiers::none());
            visual.run_until_parked();
            settle(app, cx);
        }

        fn handed(app: &AppCoordinator, tab: &TabId) -> oneshot::Receiver<Outcome> {
            let (reply, answer) = oneshot::channel();
            let id = next_id();
            app.begin_handoff(
                tab.clone(),
                Pending {
                    id: id.clone(),
                    connection: 1,
                    card: HandoffCard {
                        id,
                        site: site_of("https://bank.example/login"),
                        reason: "Solve the CAPTCHA".into(),
                        hint: None,
                        collapsed: false,
                    },
                    reply,
                },
            )
            .expect("the tab is handed over");
            answer
        }

        #[gpui::test]
        fn pressing_done_on_the_card_answers_through_the_app(cx: &mut TestAppContext) {
            let (app, tab, handle) = opened(cx);
            let mut answer = handed(&app, &tab);
            settle(&app, cx);
            press(&app, cx, handle, "handoff-done");
            assert_eq!(answer.try_recv(), Ok(Some(Outcome::Done)));
            assert!(!app.handoff_held(&tab), "the card goes with the answer");
        }

        #[gpui::test]
        fn pressing_cancel_on_the_card_answers_through_the_app(cx: &mut TestAppContext) {
            let (app, tab, handle) = opened(cx);
            let mut answer = handed(&app, &tab);
            settle(&app, cx);
            press(&app, cx, handle, "handoff-cancel");
            assert_eq!(answer.try_recv(), Ok(Some(Outcome::Cancelled)));
            assert!(!app.handoff_held(&tab));
        }

        fn shows(cx: &mut TestAppContext, handle: AnyWindowHandle, selector: &'static str) -> bool {
            let mut visual = VisualTestContext::from_window(handle, cx);
            visual.run_until_parked();
            visual.debug_bounds(selector).is_some()
        }

        #[gpui::test]
        fn take_over_folds_the_card_and_the_pill_still_answers_done(cx: &mut TestAppContext) {
            let (app, tab, handle) = opened(cx);
            let mut answer = handed(&app, &tab);
            settle(&app, cx);
            press(&app, cx, handle, "handoff-take-over");
            assert!(app.handoff_card(&tab).is_some_and(|card| card.collapsed));
            assert!(!shows(cx, handle, "handoff-card"), "the card folds away");
            assert_eq!(answer.try_recv(), Ok(None), "the agent keeps waiting");
            press(&app, cx, handle, "handoff-pill-done");
            assert_eq!(answer.try_recv(), Ok(Some(Outcome::Done)));
            assert!(!app.handoff_held(&tab));
        }

        #[gpui::test]
        fn a_press_in_the_page_folds_the_card_and_cancel_still_answers(cx: &mut TestAppContext) {
            let (app, tab, handle) = opened(cx);
            let mut answer = handed(&app, &tab);
            settle(&app, cx);
            app.person_pressed_page(&tab);
            settle(&app, cx);
            assert!(
                shows(cx, handle, "handoff-pill"),
                "the pill replaces the card"
            );
            press(&app, cx, handle, "handoff-pill-cancel");
            assert_eq!(answer.try_recv(), Ok(Some(Outcome::Cancelled)));
        }

        #[gpui::test]
        fn the_agents_own_input_never_folds_the_card(cx: &mut TestAppContext) {
            let (app, tab, handle) = opened(cx);
            let _answer = handed(&app, &tab);
            settle(&app, cx);
            let stamp = app.note_agent_input(7, tab.clone());
            app.land_agent_input(7, tab.clone(), stamp, Some((20, 30)));
            app.person_pressed_page(&tab);
            settle(&app, cx);
            assert!(shows(cx, handle, "handoff-card"), "the card stays open");
            assert!(!app.handoff_card(&tab).is_some_and(|card| card.collapsed));
        }
    }
}
