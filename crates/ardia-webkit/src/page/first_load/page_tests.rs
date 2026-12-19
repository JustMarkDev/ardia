use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::tests::permutations;
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Policy {
    Allow,
    Cancel,
}

type Log<T> = Rc<RefCell<Vec<T>>>;

#[derive(Default)]
struct Tab {
    slot: FirstLoadSlot,
    closed: Cell<bool>,
    unadopted: Cell<bool>,
    parked: RefCell<Vec<String>>,
    own: RefCell<OwnNavigations<String>>,
    sent: Log<String>,
}

struct Deciding(Rc<Tab>);

impl PageNavigationTarget for Deciding {
    fn owned(&self) -> bool {
        !self.0.closed.get() && !self.0.unadopted.get()
    }

    fn take_held(&self, ticket: u64) -> Option<PageHold> {
        self.0.slot.take_page(ticket)
    }
}

struct Typed(Rc<Tab>);

impl FirstLoadTarget for Typed {
    fn owned(&self) -> bool {
        !self.0.closed.get()
    }
    fn armed(&self, ticket: u64) -> bool {
        self.0.slot.holds(ticket)
    }
    fn idle(&self) -> bool {
        true
    }
    fn disarm(&self) {
        self.0.slot.disarm();
    }
    fn history_current(&self, _generation: u64) -> bool {
        false
    }
    fn restore(&self, _state: &[u8]) -> bool {
        false
    }
    fn load(&self, url: &str) {
        self.0.own.borrow_mut().sent(url.to_owned());
        self.0.sent.borrow_mut().push(url.to_owned());
    }
}

#[derive(Default)]
struct Rules {
    attached: Cell<bool>,
    capping: Cell<bool>,
    waiting: RefCell<Vec<Box<dyn FnOnce()>>>,
}

impl Rules {
    fn when_ready(&self, run: Box<dyn FnOnce()>) {
        if self.attached.get() {
            run();
        } else {
            self.waiting.borrow_mut().push(run);
        }
    }

    fn open(&self) -> bool {
        self.attached.get() || self.capping.get()
    }

    fn attach(&self) {
        self.attached.set(true);
        self.flush();
    }

    fn cap(&self) {
        self.capping.set(true);
        self.flush();
        self.capping.set(false);
    }

    fn flush(&self) {
        let waiting = std::mem::take(&mut *self.waiting.borrow_mut());
        for run in waiting {
            run();
        }
    }
}

struct World {
    tab: RefCell<Option<Rc<Tab>>>,
    rules: Rc<Rules>,
    answers: Log<(String, Policy)>,
    sent: Log<String>,
}

impl World {
    fn new() -> Self {
        let tab = Rc::new(Tab::default());
        let sent = tab.sent.clone();
        Self {
            tab: RefCell::new(Some(tab)),
            rules: Rc::default(),
            answers: Rc::default(),
            sent,
        }
    }

    fn tab(&self) -> Rc<Tab> {
        self.tab.borrow().clone().expect("the tab was freed")
    }

    fn free(&self) {
        self.tab.borrow_mut().take();
    }

    fn holding(&self) -> bool {
        self.tab().slot.holding_page()
    }

    fn stop(&self) {
        self.tab().slot.disarm();
    }

    fn popup() -> Self {
        let world = Self::new();
        world.tab().unadopted.set(true);
        world
    }

    fn adopt(&self) {
        let tab = self.tab();
        tab.unadopted.set(false);
        let parked = std::mem::take(&mut *tab.parked.borrow_mut());
        for url in parked {
            self.page_navigates(&url);
        }
    }

    fn parked(&self) -> Vec<String> {
        self.tab().parked.borrow().clone()
    }

    fn page_navigates(&self, url: &str) {
        let tab = self.tab();
        if parks_until_adopted(url, !tab.unadopted.get()) {
            tab.parked.borrow_mut().push(url.to_owned());
            return;
        }
        let browser = !waits_for_rules(url)
            || !tab
                .own
                .borrow_mut()
                .started_by_page(|sent| same_request(sent, url));
        let seen = self.answers.clone();
        let rules = self.rules.clone();
        let name = url.to_owned();
        let answer = crate::answer::Answer::new(Policy::Cancel, move |policy| {
            assert!(
                policy == Policy::Cancel || browser || rules.open(),
                "{name} allowed before the rules attached or the cap ran out"
            );
            seen.borrow_mut().push((name, policy));
        });
        let settle: PageHold = Box::new(move |outcome| {
            answer.give(if outcome == FirstLoadOutcome::Loaded {
                Policy::Allow
            } else {
                Policy::Cancel
            });
        });
        if browser {
            settle(FirstLoadOutcome::Loaded);
            return;
        }
        let ticket = tab.slot.hold_page(settle);
        let weak = Rc::downgrade(&tab);
        let gate = self.rules.clone();
        begin_page_navigation(
            ticket,
            move || weak.upgrade().map(Deciding),
            move |run| gate.when_ready(run),
        );
    }

    fn types(&self, url: &str) {
        let tab = self.tab();
        let ticket = tab.slot.arm();
        let weak = Rc::downgrade(&tab);
        let gate = self.rules.clone();
        begin_navigation(
            ticket,
            url.to_owned(),
            move || weak.upgrade().map(Typed),
            move |run| gate.when_ready(run),
            |_| {},
        );
    }

    fn close(&self) {
        let tab = self.tab();
        tab.closed.set(true);
        tab.slot.close_page();
    }

    fn answers(&self) -> Vec<(String, Policy)> {
        self.answers.borrow().clone()
    }

    fn sent(&self) -> Vec<String> {
        self.sent.borrow().clone()
    }
}

fn said(pairs: &[(&str, Policy)]) -> Vec<(String, Policy)> {
    pairs
        .iter()
        .map(|(url, policy)| ((*url).to_owned(), *policy))
        .collect()
}

const LINK: &str = "https://example.com/link";
const TYPED: &str = "https://example.com/typed";
const SCRIPT: &str = "https://example.com/script";

#[test]
fn a_page_started_navigation_waits_for_the_rules_and_is_allowed_once() {
    let world = World::new();
    world.page_navigates(LINK);
    assert!(world.answers().is_empty(), "answered before the rules");
    assert!(world.holding());
    world.rules.attach();
    world.rules.attach();
    assert_eq!(world.answers(), said(&[(LINK, Policy::Allow)]));
    assert!(!world.holding());
}

#[test]
fn the_one_second_cap_allows_a_held_page_navigation_once() {
    let world = World::new();
    world.page_navigates(LINK);
    world.rules.cap();
    world.rules.attach();
    assert_eq!(world.answers(), said(&[(LINK, Policy::Allow)]));
}

#[test]
fn a_page_navigation_is_allowed_at_once_when_the_rules_are_attached() {
    let world = World::new();
    world.rules.attach();
    world.page_navigates(LINK);
    assert_eq!(world.answers(), said(&[(LINK, Policy::Allow)]));
    assert!(!world.holding());
}

#[test]
fn closing_the_tab_cancels_a_held_page_navigation_at_once_and_only_once() {
    let world = World::new();
    world.page_navigates(LINK);
    world.close();
    assert_eq!(world.answers(), said(&[(LINK, Policy::Cancel)]));
    world.close();
    world.rules.attach();
    assert_eq!(world.answers(), said(&[(LINK, Policy::Cancel)]));
}

#[test]
fn a_tab_freed_while_holding_answers_cancel_once_and_the_gate_finds_nothing() {
    let world = World::new();
    world.page_navigates(LINK);
    world.free();
    assert_eq!(world.answers(), said(&[(LINK, Policy::Cancel)]));
    world.rules.attach();
    assert_eq!(world.answers(), said(&[(LINK, Policy::Cancel)]));
}

#[test]
fn a_newer_page_navigation_cancels_the_older_held_one() {
    let world = World::new();
    world.page_navigates(LINK);
    world.page_navigates(SCRIPT);
    assert_eq!(world.answers(), said(&[(LINK, Policy::Cancel)]));
    world.rules.attach();
    assert_eq!(
        world.answers(),
        said(&[(LINK, Policy::Cancel), (SCRIPT, Policy::Allow)])
    );
}

#[test]
fn an_adopted_popups_held_decisions_wait_for_the_rules_and_only_the_newest_is_allowed() {
    let world = World::new();
    for url in [LINK, SCRIPT] {
        world.page_navigates(url);
    }
    world.rules.cap();
    assert_eq!(
        world.answers(),
        said(&[(LINK, Policy::Cancel), (SCRIPT, Policy::Allow)])
    );
}

#[test]
fn a_newer_typed_url_cancels_a_held_page_navigation_and_is_not_clobbered_by_it() {
    let world = World::new();
    world.page_navigates(LINK);
    world.types(TYPED);
    assert_eq!(world.answers(), said(&[(LINK, Policy::Cancel)]));
    world.rules.attach();
    assert_eq!(world.sent(), vec![TYPED.to_owned()]);
    assert_eq!(world.answers(), said(&[(LINK, Policy::Cancel)]));
}

#[test]
fn a_page_navigation_newer_than_a_waiting_typed_url_wins() {
    let world = World::new();
    world.types(TYPED);
    world.page_navigates(LINK);
    world.rules.attach();
    assert!(world.sent().is_empty());
    assert_eq!(world.answers(), said(&[(LINK, Policy::Allow)]));
}

#[test]
fn stopping_cancels_a_held_page_navigation() {
    let world = World::new();
    world.page_navigates(LINK);
    world.stop();
    world.rules.attach();
    assert_eq!(world.answers(), said(&[(LINK, Policy::Cancel)]));
}

#[test]
fn the_browsers_own_request_skips_the_second_wait_but_the_page_still_waits() {
    let world = World::new();
    world.types(TYPED);
    world.rules.cap();
    assert_eq!(world.sent(), vec![TYPED.to_owned()]);
    world.page_navigates(&format!("{TYPED}/"));
    assert_eq!(
        world.answers(),
        said(&[(&format!("{TYPED}/"), Policy::Allow)])
    );
    world.page_navigates(TYPED);
    assert_eq!(
        world.answers().len(),
        1,
        "a second request to the same URL is the page's"
    );
    world.rules.attach();
    assert_eq!(world.answers()[1], (TYPED.to_owned(), Policy::Allow));
}

const BLANK: &str = "about:blank";

#[test]
fn about_blank_on_a_live_unadopted_popup_is_allowed_at_once_while_the_rules_compile() {
    let world = World::popup();
    world.page_navigates(BLANK);
    assert_eq!(world.answers(), said(&[(BLANK, Policy::Allow)]));
    assert!(!world.holding());
    world.rules.attach();
    world.adopt();
    assert_eq!(world.answers(), said(&[(BLANK, Policy::Allow)]));
}

#[test]
fn about_blank_on_a_live_unadopted_popup_is_allowed_at_once_when_the_rules_are_attached() {
    let world = World::popup();
    world.rules.attach();
    world.page_navigates(BLANK);
    assert_eq!(world.answers(), said(&[(BLANK, Policy::Allow)]));
}

#[test]
fn about_blank_on_an_unadopted_popup_dropped_before_the_rules_is_answered_once() {
    let world = World::popup();
    world.page_navigates(BLANK);
    world.free();
    world.rules.attach();
    assert_eq!(world.answers(), said(&[(BLANK, Policy::Allow)]));
}

#[test]
fn a_web_navigation_on_an_unadopted_popup_parks_then_waits_for_the_rules_after_adoption() {
    let world = World::popup();
    world.page_navigates(LINK);
    assert_eq!(world.parked(), vec![LINK.to_owned()]);
    world.rules.cap();
    assert!(
        world.answers().is_empty(),
        "a parked decision answered before adoption"
    );
    world.adopt();
    assert!(
        world.answers().is_empty(),
        "an adopted decision skipped the rules"
    );
    world.rules.attach();
    assert_eq!(world.answers(), said(&[(LINK, Policy::Allow)]));
}

#[test]
fn only_about_urls_skip_the_rules_and_only_unbound_web_urls_park() {
    for url in [BLANK, "about:srcdoc", "ABOUT:blank"] {
        assert!(!waits_for_rules(url), "{url}");
        assert!(!parks_until_adopted(url, false), "{url}");
    }
    for url in [
        LINK,
        "http://example.com/",
        "data:text/html,x",
        "blob:https://example.com/id",
        "file:///tmp/a.html",
        "https://example.com/about:blank",
    ] {
        assert!(waits_for_rules(url), "{url}");
        assert!(parks_until_adopted(url, false), "{url}");
        assert!(!parks_until_adopted(url, true), "{url}");
    }
}

#[test]
fn same_request_ignores_only_a_trailing_slash() {
    assert!(same_request("https://example.com", "https://example.com/"));
    assert!(same_request(
        "https://example.com/a/",
        "https://example.com/a"
    ));
    assert!(!same_request(
        "https://example.com/a",
        "https://example.com/b"
    ));
    assert!(!same_request(
        "https://example.com/a",
        "https://example.com/a?x"
    ));
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Waiting {
    Own(&'static str),
    Page(&'static str),
}

fn cancel_waiting_page(waiting: &mut Option<Waiting>, answers: &mut Vec<(String, Policy)>) {
    if let Some(Waiting::Page(url)) = waiting.take() {
        answers.push((url.to_owned(), Policy::Cancel));
    }
}

#[test]
fn every_interleaving_of_rules_cap_close_free_typing_page_navigation_and_stop_answers_each_decision_once()
 {
    #[derive(Clone, Copy, Debug)]
    enum Step {
        Rules,
        Cap,
        Close,
        Type,
        Page,
        Stop,
    }
    let steps = [
        Step::Rules,
        Step::Cap,
        Step::Close,
        Step::Type,
        Step::Page,
        Step::Stop,
    ];
    let mut explored = 0;
    for order in permutations(&steps) {
        for frees in [false, true] {
            let world = World::new();
            world.page_navigates(LINK);
            let mut answers: Vec<(String, Policy)> = Vec::new();
            let mut sent: Vec<String> = Vec::new();
            let mut waiting = Some(Waiting::Page(LINK));
            let mut attached = false;
            let mut gone = false;
            let mut asked = vec![LINK];
            for step in &order {
                match step {
                    Step::Rules | Step::Cap => {
                        if matches!(step, Step::Rules) {
                            attached = true;
                            world.rules.attach();
                        } else {
                            world.rules.cap();
                        }
                        match waiting.take() {
                            Some(Waiting::Own(url)) => sent.push(url.to_owned()),
                            Some(Waiting::Page(url)) => {
                                answers.push((url.to_owned(), Policy::Allow))
                            }
                            None => {}
                        }
                    }
                    Step::Close if frees => {
                        world.free();
                        gone = true;
                        cancel_waiting_page(&mut waiting, &mut answers);
                    }
                    Step::Close => {
                        world.close();
                        gone = true;
                        cancel_waiting_page(&mut waiting, &mut answers);
                    }
                    Step::Type | Step::Page | Step::Stop if gone => {}
                    Step::Type => {
                        world.types(TYPED);
                        cancel_waiting_page(&mut waiting, &mut answers);
                        if attached {
                            sent.push(TYPED.to_owned());
                        } else {
                            waiting = Some(Waiting::Own(TYPED));
                        }
                    }
                    Step::Page => {
                        world.page_navigates(SCRIPT);
                        asked.push(SCRIPT);
                        cancel_waiting_page(&mut waiting, &mut answers);
                        if attached {
                            answers.push((SCRIPT.to_owned(), Policy::Allow));
                        } else {
                            waiting = Some(Waiting::Page(SCRIPT));
                        }
                    }
                    Step::Stop => {
                        world.stop();
                        cancel_waiting_page(&mut waiting, &mut answers);
                    }
                }
                assert_eq!(
                    world.answers(),
                    answers,
                    "{order:?} frees={frees} after {step:?}"
                );
                assert_eq!(world.sent(), sent, "{order:?} frees={frees} after {step:?}");
            }
            assert_eq!(
                waiting, None,
                "{order:?} left a decision waiting after the rules"
            );
            for url in asked {
                let times = answers.iter().filter(|(said, _)| said == url).count();
                assert_eq!(
                    times, 1,
                    "{order:?} frees={frees} answered {url} {times} times"
                );
            }
            if let Some((_, Policy::Allow)) = answers.iter().find(|(url, _)| url == LINK) {
                assert!(
                    !order
                        .iter()
                        .take_while(|step| !matches!(step, Step::Rules | Step::Cap))
                        .any(|step| matches!(
                            step,
                            Step::Type | Step::Page | Step::Stop | Step::Close
                        )),
                    "{order:?} allowed the first link after something newer"
                );
            }
            explored += 1;
        }
    }
    assert_eq!(explored, 1440);
}
