use std::collections::VecDeque;
use std::time::{Duration, Instant};

use ardia_engine::{EngineTabId, PageMessage};
use serde_json::Value;

use crate::coordinator::AppCoordinator;

pub const NOTE_LIFETIME: Duration = Duration::from_secs(2);
pub const NOTES_KEPT: usize = 4;
pub const HIDDEN_NOTE_LIFETIME: Duration = Duration::from_secs(1);
pub const MATCH_TRIES: u32 = 8;
pub const MATCH_STEP: Duration = Duration::from_millis(25);
pub const ACTIVATION_LIFESPAN: Duration = Duration::from_secs(5);
pub const NOTE_IN_FLIGHT: Duration = Duration::from_millis(200);
pub const LATE_NOTE_TRIES: u32 = 2;
pub const BLOCKED_REDIRECT_WINDOW: Duration = Duration::from_secs(10);
const MAX_URL: usize = 8192;

const PAIR_WITHIN: Duration = Duration::from_millis(250);
const FRESH_NOTE: Duration = Duration::from_millis(50);
const OLDER_TAB: Duration = Duration::from_millis(50);
const UNBOUND: Duration = Duration::from_secs(1);
const BLANK_TABS_KEPT: usize = 8;
const BLANK_NOTES_KEPT: usize = 8;

static LAST_INPUT: crate::control_scope::PerScope<Option<Instant>> =
    crate::control_scope::PerScope::new();

pub fn note_input(at: Instant) {
    LAST_INPUT.with(|last| *last = Some(at));
}

pub fn since_input(now: Instant) -> Option<Duration> {
    LAST_INPUT
        .with(|last| *last)
        .map(|at| now.saturating_duration_since(at))
}

pub fn may_hold_activation(now: Instant) -> bool {
    since_input(now).is_some_and(|since| since <= ACTIVATION_LIFESPAN)
}

pub fn holds_for_note(since_input: Option<Duration>, test_input: bool, tries: u32) -> bool {
    let note_in_flight = since_input.is_some_and(|since| since <= NOTE_IN_FLIGHT);
    let activated = test_input || since_input.is_some_and(|since| since <= ACTIVATION_LIFESPAN);
    note_in_flight || (activated && tries < LATE_NOTE_TRIES)
}

pub fn is_web_address(url: &str) -> bool {
    if url.is_empty() || url.len() > MAX_URL {
        return false;
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return false;
    }
    url::Url::parse(url).is_ok_and(|parsed| {
        parsed.host_str().is_some_and(|host| !host.is_empty())
            && parsed.username().is_empty()
            && parsed.password().is_none()
    })
}

fn gap(a: Instant, b: Instant) -> Duration {
    if a > b { a - b } else { b - a }
}

#[derive(Clone, Debug)]
struct Note {
    url: String,
    at: Instant,
    mouse: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotedClick {
    pub url: String,
    pub mouse: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkClick {
    Unmatched,
    Matched,
    PlainMouse,
}

impl Note {
    fn waiting_for_newer_tab(&self, tab: Instant, now: Instant) -> bool {
        now.saturating_duration_since(self.at) < FRESH_NOTE
            && self.at.saturating_duration_since(tab) > OLDER_TAB
    }

    fn into_click(self) -> NotedClick {
        NotedClick {
            url: self.url,
            mouse: self.mouse,
        }
    }
}

#[derive(Clone, Debug)]
struct BlankTab {
    id: EngineTabId,
    at: Instant,
    url: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct BlankWindowPairing {
    tabs: VecDeque<BlankTab>,
    notes: VecDeque<Note>,
}

impl BlankWindowPairing {
    pub fn opened_blank(&mut self, tab: EngineTabId, now: Instant) {
        self.expire(now);
        self.tabs.push_back(BlankTab {
            id: tab,
            at: now,
            url: None,
        });
        while self.tabs.len() > BLANK_TABS_KEPT {
            self.tabs.pop_front();
        }
    }

    pub fn noted(&mut self, url: String, now: Instant) {
        self.expire(now);
        self.notes.push_back(Note {
            url,
            at: now,
            mouse: false,
        });
        while self.notes.len() > BLANK_NOTES_KEPT {
            self.notes.pop_front();
        }
    }

    pub fn take(&mut self, tab: EngineTabId, now: Instant) -> Option<String> {
        self.bind(now);
        self.expire(now);
        let found = self.tabs.iter().position(|t| t.id == tab)?;
        self.tabs[found].url.as_ref()?;
        self.tabs.remove(found).and_then(|t| t.url)
    }

    pub fn forget(&mut self, tab: EngineTabId) {
        self.tabs.retain(|t| t.id != tab);
    }

    pub fn pending_tabs(&self) -> usize {
        self.tabs.len()
    }

    pub fn pending_notes(&self) -> usize {
        self.notes.len()
    }

    fn waiting_for_fresh_note(&self, tab: EngineTabId, now: Instant) -> bool {
        self.tabs.iter().any(|t| {
            t.id == tab
                && t.url.is_none()
                && self.notes.iter().any(|note| {
                    note.waiting_for_newer_tab(t.at, now) && gap(note.at, t.at) <= PAIR_WITHIN
                })
        })
    }

    fn expire(&mut self, now: Instant) {
        let notes = self.notes.clone();
        let near_note = |at: Instant| notes.iter().any(|n| gap(n.at, at) <= PAIR_WITHIN);
        self.tabs.retain(|t| {
            t.url.is_some() || now.saturating_duration_since(t.at) <= UNBOUND || near_note(t.at)
        });
        let tabs = self.tabs.clone();
        let near_tab = |at: Instant| {
            tabs.iter()
                .any(|t| t.url.is_none() && gap(t.at, at) <= PAIR_WITHIN)
        };
        self.notes
            .retain(|n| now.saturating_duration_since(n.at) <= UNBOUND || near_tab(n.at));
    }

    fn bind(&mut self, now: Instant) {
        loop {
            let mut best: Option<(usize, usize, Duration)> = None;
            for (ti, tab) in self.tabs.iter().enumerate() {
                if tab.url.is_some() {
                    continue;
                }
                for (ni, note) in self.notes.iter().enumerate() {
                    let distance = gap(note.at, tab.at);
                    let closest = best.map_or(PAIR_WITHIN, |(_, _, d)| d);
                    if distance > closest || (best.is_some() && distance == closest) {
                        continue;
                    }
                    if note.waiting_for_newer_tab(tab.at, now) {
                        continue;
                    }
                    best = Some((ti, ni, distance));
                }
            }
            let Some((ti, ni, _)) = best else {
                return;
            };
            let note = self.notes.remove(ni).map(|n| n.url);
            self.tabs[ti].url = note;
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct LinkNotes {
    notes: VecDeque<Note>,
    blank: BlankWindowPairing,
}

impl LinkNotes {
    pub fn note(&mut self, url: &str, blank_window: bool, now: Instant) {
        self.note_click(url, blank_window, false, now);
    }

    pub fn note_click(&mut self, url: &str, blank_window: bool, mouse: bool, now: Instant) {
        if !is_web_address(url) {
            return;
        }
        if blank_window {
            return self.blank.noted(url.to_owned(), now);
        }
        self.drop_stale(now);
        self.notes.push_back(Note {
            url: url.to_owned(),
            at: now,
            mouse,
        });
        while self.notes.len() > NOTES_KEPT {
            self.notes.pop_front();
        }
    }

    pub fn opened_blank(&mut self, tab: EngineTabId, now: Instant) {
        self.blank.opened_blank(tab, now);
    }

    pub fn forget_blank(&mut self, tab: EngineTabId) {
        self.blank.forget(tab);
    }

    pub fn take_for(&mut self, urls: &[&str], now: Instant) -> Option<String> {
        self.take_click_for(urls, now).map(|click| click.url)
    }

    pub fn take_click_for(&mut self, urls: &[&str], now: Instant) -> Option<NotedClick> {
        self.drop_stale(now);
        let found = self
            .notes
            .iter()
            .rposition(|n| urls.contains(&n.url.as_str()))?;
        self.notes.remove(found).map(Note::into_click)
    }

    pub fn take_hidden(&mut self, tab: EngineTabId, now: Instant) -> Option<String> {
        self.take_hidden_click(tab, now).map(|click| click.url)
    }

    pub fn take_hidden_click(&mut self, tab: EngineTabId, now: Instant) -> Option<NotedClick> {
        if let Some(url) = self.blank.take(tab, now) {
            return Some(NotedClick { url, mouse: false });
        }
        self.drop_stale(now);
        let newest = self.notes.back()?;
        if now.saturating_duration_since(newest.at) > HIDDEN_NOTE_LIFETIME {
            return None;
        }
        self.notes.pop_back().map(|note| NotedClick {
            url: note.url,
            mouse: false,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.notes.is_empty() && self.blank.pending_tabs() == 0 && self.blank.pending_notes() == 0
    }

    fn drop_stale(&mut self, now: Instant) {
        self.notes
            .retain(|n| now.saturating_duration_since(n.at) < NOTE_LIFETIME);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkWait {
    Matched,
    Skipped,
    TimedOut,
}

impl LinkWait {
    pub fn field(self) -> &'static str {
        match self {
            LinkWait::Matched => "link_tabs_matched",
            LinkWait::Skipped => "link_tab_waits_skipped",
            LinkWait::TimedOut => "link_tab_wait_timeouts",
        }
    }
}

pub fn link_wait(clicked: bool, holding: bool, tries: u32) -> Option<LinkWait> {
    if clicked {
        Some(LinkWait::Matched)
    } else if tries >= MATCH_TRIES || (!holding && tries > 0) {
        Some(LinkWait::TimedOut)
    } else if holding {
        None
    } else {
        Some(LinkWait::Skipped)
    }
}

pub fn waits_for_click(disposition: &str) -> bool {
    disposition == "foreground_tab"
}

impl AppCoordinator {
    pub(crate) fn note_link_click_message(&self, engine_tab: EngineTabId, message: &PageMessage) {
        let Some(data) = message.data() else {
            return;
        };
        let Some(url) = data.get("url").and_then(Value::as_str) else {
            return;
        };
        let flag = |key: &str| data.get(key).and_then(Value::as_bool).unwrap_or(false);
        let (blank_window, mouse) = (flag("blankWindow"), flag("mouse"));
        self.bridge
            .lock()
            .link_notes
            .entry(engine_tab)
            .or_default()
            .note_click(url, blank_window, mouse, Instant::now());
    }

    pub(crate) fn shelve_blocked_link_peek(&self, event: &ardia_engine::EngineEvent) {
        let (tab, url) = match event {
            ardia_engine::EngineEvent::UrlChanged { tab, url } => (*tab, url),
            ardia_engine::EngineEvent::TabWillClose { tab } => {
                let listed = {
                    let bridge = self.bridge.lock();
                    if bridge.link_peek_count == 0 {
                        return;
                    }
                    bridge.tabs.by_right(tab).cloned()
                };
                let state = self.store.snapshot();
                self.bridge
                    .lock()
                    .retain_link_peeks(Instant::now(), |peek| {
                        Some(peek) != listed.as_ref()
                            && state.tab(peek.as_str()).is_some_and(|t| t.live.peek)
                    });
                return;
            }
            _ => return,
        };
        let Some(listed) = self.state_tab(tab) else {
            return;
        };
        if !crate::content_blocker::is_blocked_page(url) {
            return;
        }
        let opened = self.bridge.lock().take_link_peek(&listed);
        if opened.is_none_or(|at| at.elapsed() > BLOCKED_REDIRECT_WINDOW) {
            return;
        }
        let state = self.store.snapshot();
        let Some(window) = state.tab(listed.as_str()).map(|t| t.window_id.clone()) else {
            return;
        };
        let source = state
            .window(window.as_str())
            .and_then(|w| w.chrome.peek.as_ref())
            .filter(|peek| peek.tab_id == listed)
            .and_then(|peek| peek.source_tab_id.clone());
        let Some(source) = source else {
            return;
        };
        if let Err(problem) = self.dispatch_action(ardia_state::Action::PromotePeekBehind {
            window: window.clone(),
        }) {
            log::debug!("a blocked link's peek stayed a peek: {problem}");
            return;
        }
        log::info!("{listed} landed on the blocked page, so it opens behind {source}");
        ardia_telemetry::counts::count("content_blocker_pages_behind");
        self.note_background_tab(&window, &listed, source);
    }

    pub(crate) fn note_blank_link_tab(&self, opener: EngineTabId, tab: EngineTabId) {
        self.bridge
            .lock()
            .link_notes
            .entry(opener)
            .or_default()
            .opened_blank(tab, Instant::now());
    }

    pub(crate) fn forget_link_notes(&self, tab: EngineTabId) {
        let mut bridge = self.bridge.lock();
        bridge.link_notes.remove(&tab);
        for notes in bridge.link_notes.values_mut() {
            notes.forget_blank(tab);
        }
        bridge.link_clicks.remove(&tab);
        bridge.link_waits.remove(&tab);
    }

    pub(crate) fn link_click_decided(&self, tab: EngineTabId) -> bool {
        let bridge = self.bridge.lock();
        bridge.link_clicks.contains_key(&tab) || bridge.link_waits.contains(&tab)
    }

    pub(crate) fn opened_by_click(&self, tab: EngineTabId, disposition: &str) -> bool {
        !waits_for_click(disposition) || self.link_click(tab) != LinkClick::Unmatched
    }

    pub(crate) fn opened_by_plain_mouse_click(&self, tab: EngineTabId) -> bool {
        self.link_click(tab) == LinkClick::PlainMouse
    }

    pub(crate) fn plain_window_click_may_open_app(
        &self,
        pending: &crate::events_pump::PendingLink,
    ) -> bool {
        if !cfg!(target_os = "macos") || pending.disposition != "window" || self.config.background {
            return false;
        }
        let state = self.store.snapshot();
        state.settings.open_links_in_apps
            && state
                .window(pending.window.as_str())
                .is_some_and(|window| window.kind == ardia_state::windows::WindowKind::Main)
            && crate::new_tab_links::click_keys(
                &crate::peek_links::last_mouse_up(),
                self.clock_now(),
                false,
            ) == Some(0)
    }

    fn link_click(&self, tab: EngineTabId) -> LinkClick {
        self.bridge
            .lock()
            .link_clicks
            .get(&tab)
            .copied()
            .unwrap_or(LinkClick::Unmatched)
    }

    fn link_tab_open(&self, tab: EngineTabId) -> Option<String> {
        if self.bridge.lock().closing_tabs.contains(&tab) {
            return None;
        }
        self.engine()
            .and_then(|engine| engine.tab_info(tab).ok())
            .filter(|info| !info.closed)
            .map(|info| info.url)
    }

    pub(crate) fn match_link_click(
        &self,
        tab: EngineTabId,
        opener: EngineTabId,
        first_url: String,
        hidden: bool,
        tries: u32,
        then: impl FnOnce(&AppCoordinator) + Send + 'static,
    ) {
        let waiting = {
            let mut bridge = self.bridge.lock();
            if tries == 0 {
                !bridge.link_waits.insert(tab)
            } else {
                !bridge.link_waits.contains(&tab)
            }
        };
        if waiting && tries == 0 {
            log::debug!("{tab} is already waiting for its link note");
            return;
        }
        if waiting {
            return;
        }
        let Some(current) = self.link_tab_open(tab) else {
            self.bridge.lock().link_waits.remove(&tab);
            return;
        };
        let now = Instant::now();
        let (clicked, waiting_for_blank) = {
            let mut bridge = self.bridge.lock();
            let notes = bridge.link_notes.entry(opener).or_default();
            let clicked = notes
                .take_click_for(&[first_url.as_str(), current.as_str()], now)
                .or_else(|| hidden.then(|| notes.take_hidden_click(tab, now)).flatten());
            (
                clicked,
                hidden && notes.blank.waiting_for_fresh_note(tab, now),
            )
        };
        let holding = waiting_for_blank
            || holds_for_note(
                since_input(now),
                crate::peek_links::peek_test_hooks(),
                tries,
            );
        let wait = match link_wait(clicked.is_some(), holding, tries) {
            Some(wait) => wait,
            None => {
                let slot = std::sync::Arc::new(parking_lot::Mutex::new(Some(then)));
                let held = std::sync::Arc::clone(&slot);
                let started = self.later_under(
                    "ardia-link-click",
                    crate::counted::token(),
                    MATCH_STEP,
                    move |me| {
                        let taken = held.lock().take();
                        if let Some(then) = taken {
                            me.match_link_click(tab, opener, first_url, hidden, tries + 1, then);
                        }
                    },
                );
                if started {
                    return;
                }
                let taken = slot.lock().take();
                let Some(then) = taken else {
                    return;
                };
                self.finish_link_click(tab, opener, None, LinkWait::TimedOut, tries);
                return then(self);
            }
        };
        self.finish_link_click(tab, opener, clicked, wait, tries);
        then(self);
    }

    fn finish_link_click(
        &self,
        tab: EngineTabId,
        opener: EngineTabId,
        clicked: Option<NotedClick>,
        wait: LinkWait,
        tries: u32,
    ) {
        {
            let mut bridge = self.bridge.lock();
            bridge.link_waits.remove(&tab);
            if clicked.is_none()
                && let Some(notes) = bridge.link_notes.get_mut(&opener)
            {
                notes.forget_blank(tab);
            }
            let click = match &clicked {
                Some(click) if click.mouse => LinkClick::PlainMouse,
                Some(_) => LinkClick::Matched,
                None => LinkClick::Unmatched,
            };
            bridge.link_clicks.insert(tab, click);
        }
        log::debug!("{tab} from {opener}: link wait {wait:?} after {tries} tries");
        ardia_telemetry::counts::count(wait.field());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(n: u64) -> EngineTabId {
        EngineTabId::from_raw(n).expect("a tab id")
    }

    #[test]
    fn only_plain_web_addresses_are_noted() {
        assert!(is_web_address("https://example.com/a"));
        assert!(is_web_address("HTTP://example.com"));
        assert!(!is_web_address("javascript:alert(1)"));
        assert!(!is_web_address("https://user:pw@example.com/"));
        assert!(!is_web_address("https://exa mple.com/"));
        assert!(!is_web_address("https://"));
        assert!(!is_web_address(&format!(
            "https://e.com/{}",
            "a".repeat(MAX_URL)
        )));
    }

    #[test]
    fn a_note_matches_the_tab_with_its_address_once() {
        let now = Instant::now();
        let mut notes = LinkNotes::default();
        notes.note("https://a.example/", false, now);
        notes.note("https://b.example/", false, now);
        assert_eq!(
            notes.take_for(&["", "https://b.example/"], now).as_deref(),
            Some("https://b.example/")
        );
        assert_eq!(notes.take_for(&["https://b.example/"], now), None);
        assert_eq!(
            notes.take_for(&["https://a.example/"], now).as_deref(),
            Some("https://a.example/")
        );
    }

    #[test]
    fn notes_last_two_seconds_and_only_the_last_four_are_kept() {
        let then = Instant::now();
        let mut notes = LinkNotes::default();
        for n in 0..6 {
            notes.note(&format!("https://{n}.example/"), false, then);
        }
        assert_eq!(notes.take_for(&["https://1.example/"], then), None);
        assert!(notes.take_for(&["https://2.example/"], then).is_some());
        let later = then + NOTE_LIFETIME;
        assert_eq!(notes.take_for(&["https://5.example/"], later), None);
    }

    #[test]
    fn a_tab_that_opened_blank_takes_the_newest_note_within_a_second() {
        let then = Instant::now();
        let mut notes = LinkNotes::default();
        notes.note("https://a.example/", false, then);
        assert_eq!(
            notes.take_hidden(
                tab(9),
                then + HIDDEN_NOTE_LIFETIME + Duration::from_millis(1)
            ),
            None
        );
        notes.note("https://b.example/", false, then);
        assert_eq!(
            notes.take_hidden(tab(9), then).as_deref(),
            Some("https://b.example/")
        );
    }

    #[test]
    fn a_blank_window_note_pairs_with_the_blank_tab_opened_near_it() {
        let then = Instant::now();
        let mut notes = LinkNotes::default();
        notes.opened_blank(tab(1), then);
        notes.note(
            "https://late.example/",
            true,
            then + Duration::from_millis(30),
        );
        let later = then + Duration::from_millis(200);
        assert_eq!(notes.take_for(&["https://late.example/"], later), None);
        assert_eq!(
            notes.take_hidden(tab(1), later).as_deref(),
            Some("https://late.example/")
        );
        assert!(notes.is_empty());
    }

    #[test]
    fn a_closed_blank_tab_leaves_the_note_to_the_next_blank_tab() {
        let then = Instant::now();
        let mut notes = LinkNotes::default();
        notes.opened_blank(tab(1), then);
        notes.forget_blank(tab(1));
        notes.opened_blank(tab(2), then + Duration::from_millis(10));
        notes.note("https://x.example/", true, then + Duration::from_millis(20));
        assert_eq!(
            notes
                .take_hidden(tab(2), then + Duration::from_millis(300))
                .as_deref(),
            Some("https://x.example/")
        );
    }

    #[test]
    fn a_blank_window_note_far_from_any_blank_tab_expires() {
        let then = Instant::now();
        let mut pairing = BlankWindowPairing::default();
        pairing.noted("https://x.example/".into(), then);
        pairing.opened_blank(tab(2), then + Duration::from_secs(2));
        assert_eq!(pairing.take(tab(2), then + Duration::from_secs(2)), None);
        assert_eq!(pairing.pending_notes(), 0);
    }

    #[test]
    fn a_fresh_note_much_newer_than_the_tab_waits_before_pairing() {
        let then = Instant::now();
        let mut pairing = BlankWindowPairing::default();
        pairing.opened_blank(tab(3), then + Duration::from_millis(110));
        let noted = then + Duration::from_millis(210);
        pairing.noted("https://y.example/".into(), noted);
        assert_eq!(
            pairing.take(tab(3), noted + Duration::from_millis(10)),
            None
        );
        let retry = noted + MATCH_STEP;
        let holding = holds_for_note(Some(retry - then), false, LATE_NOTE_TRIES);
        assert!(!holding);
        let waiting = holding || pairing.waiting_for_fresh_note(tab(3), retry);
        assert_eq!(link_wait(false, waiting, LATE_NOTE_TRIES), None);
        assert!(!pairing.waiting_for_fresh_note(tab(4), retry));
        assert!(!pairing.waiting_for_fresh_note(tab(3), noted + FRESH_NOTE));
        assert_eq!(
            pairing.take(tab(3), noted + FRESH_NOTE).as_deref(),
            Some("https://y.example/")
        );
    }

    #[test]
    fn link_waits_count_their_own_fields() {
        assert_eq!(LinkWait::Matched.field(), "link_tabs_matched");
        assert_eq!(LinkWait::Skipped.field(), "link_tab_waits_skipped");
        assert_eq!(LinkWait::TimedOut.field(), "link_tab_wait_timeouts");
        assert_eq!(link_wait(true, false, 0), Some(LinkWait::Matched));
        assert_eq!(link_wait(false, false, 0), Some(LinkWait::Skipped));
        assert_eq!(link_wait(false, true, 0), None);
        assert_eq!(link_wait(false, true, MATCH_TRIES - 1), None);
        assert_eq!(
            link_wait(false, true, MATCH_TRIES),
            Some(LinkWait::TimedOut)
        );
        assert_eq!(link_wait(true, true, MATCH_TRIES), Some(LinkWait::Matched));
        assert_eq!(
            link_wait(false, false, LATE_NOTE_TRIES),
            Some(LinkWait::TimedOut),
            "a wait that stops holding after trying counts as timed out, not skipped"
        );
        assert!(waits_for_click("foreground_tab"));
        assert!(!waits_for_click("background_tab"));
        assert!(!waits_for_click("window"));
    }

    #[test]
    fn only_a_fresh_input_holds_a_new_tab_for_the_full_note_wait() {
        let fresh = Some(Duration::from_millis(10));
        for tries in 0..MATCH_TRIES {
            assert!(
                holds_for_note(fresh, false, tries),
                "a click's note may still be in flight at try {tries}"
            );
        }
        assert!(!holds_for_note(
            Some(NOTE_IN_FLIGHT + Duration::from_millis(1)),
            false,
            LATE_NOTE_TRIES
        ));
        let stale = Some(Duration::from_secs(3));
        assert!(holds_for_note(stale, false, 0));
        assert!(holds_for_note(stale, false, LATE_NOTE_TRIES - 1));
        assert!(
            !holds_for_note(stale, false, LATE_NOTE_TRIES),
            "input seconds old gives a scripted tab a short grace, not the whole wait"
        );
        assert!(holds_for_note(None, true, 0));
        assert!(!holds_for_note(None, true, LATE_NOTE_TRIES));
        assert!(!holds_for_note(None, false, 0));
        assert!(!holds_for_note(
            Some(ACTIVATION_LIFESPAN + Duration::from_millis(1)),
            false,
            0
        ));
        let full_wait = MATCH_STEP * MATCH_TRIES;
        let stale_wait = MATCH_STEP * LATE_NOTE_TRIES;
        assert!(NOTE_IN_FLIGHT <= full_wait);
        assert!(stale_wait <= Duration::from_millis(50));
    }
}
