use std::cell::RefCell;
use std::rc::Rc;

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Call {
    Restore(Vec<u8>),
    Load(String),
}

#[derive(Default)]
struct Page {
    slot: FirstLoadSlot,
    closed: Cell<bool>,
    navigated: Cell<bool>,
    cleared_generation: Cell<Option<u64>>,
    restores: Cell<bool>,
    calls: RefCell<Vec<Call>>,
}

impl Page {
    fn restoring() -> Rc<Self> {
        let page = Rc::new(Self::default());
        page.restores.set(true);
        page
    }

    fn navigate(&self, url: &str) {
        self.slot.disarm();
        self.navigated.set(true);
        self.calls.borrow_mut().push(Call::Load(url.to_owned()));
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }
}

struct Live(Rc<Page>);

impl FirstLoadTarget for Live {
    fn owned(&self) -> bool {
        !self.0.closed.get()
    }
    fn armed(&self, ticket: u64) -> bool {
        self.0.slot.holds(ticket)
    }
    fn idle(&self) -> bool {
        !self.0.navigated.get() && self.0.calls.borrow().is_empty()
    }
    fn disarm(&self) {
        self.0.slot.disarm();
    }
    fn history_current(&self, generation: u64) -> bool {
        self.0.cleared_generation.get() != Some(generation)
    }
    fn restore(&self, state: &[u8]) -> bool {
        self.0
            .calls
            .borrow_mut()
            .push(Call::Restore(state.to_vec()));
        self.0.restores.get()
    }
    fn load(&self, url: &str) {
        self.0.calls.borrow_mut().push(Call::Load(url.to_owned()));
    }
}

type Gate = Rc<RefCell<Vec<Box<dyn FnOnce()>>>>;
type Outcomes = Rc<RefCell<Vec<FirstLoadOutcome>>>;

fn restored_plan() -> FirstLoad {
    FirstLoad {
        url: "https://example.com/a".into(),
        history: Some(SavedHistory {
            state: vec![1, 2, 3],
            generation: 7,
        }),
    }
}

fn begin(page: &Rc<Page>, plan: FirstLoad, gate: &Gate, outcomes: &Outcomes) -> u64 {
    let ticket = page.slot.arm();
    let weak = Rc::downgrade(page);
    let held = gate.clone();
    let seen = outcomes.clone();
    begin_first_load(
        ticket,
        plan,
        move || weak.upgrade().map(Live),
        move |run| held.borrow_mut().push(run),
        move |outcome| seen.borrow_mut().push(outcome),
    );
    ticket
}

fn release(gate: &Gate) {
    let waiting = std::mem::take(&mut *gate.borrow_mut());
    for run in waiting {
        run();
    }
}

#[test]
fn restored_history_waits_for_the_content_rules_before_touching_the_page() {
    let page = Page::restoring();
    let gate: Gate = Rc::default();
    let outcomes: Outcomes = Rc::default();
    begin(&page, restored_plan(), &gate, &outcomes);
    assert!(page.calls().is_empty());
    assert!(outcomes.borrow().is_empty());
    release(&gate);
    assert_eq!(page.calls(), vec![Call::Restore(vec![1, 2, 3])]);
    assert_eq!(*outcomes.borrow(), vec![FirstLoadOutcome::Restored]);
}

#[test]
fn a_restore_that_leaves_no_current_item_loads_the_url_only_after_the_rules() {
    let page = Rc::new(Page::default());
    let gate: Gate = Rc::default();
    let outcomes: Outcomes = Rc::default();
    begin(&page, restored_plan(), &gate, &outcomes);
    assert!(page.calls().is_empty());
    release(&gate);
    assert_eq!(
        page.calls(),
        vec![
            Call::Restore(vec![1, 2, 3]),
            Call::Load("https://example.com/a".into())
        ]
    );
    assert_eq!(*outcomes.borrow(), vec![FirstLoadOutcome::RestoreFellBack]);
}

#[test]
fn a_plain_first_load_waits_for_the_content_rules() {
    let page = Rc::new(Page::default());
    let gate: Gate = Rc::default();
    let outcomes: Outcomes = Rc::default();
    let plan = FirstLoad {
        url: "https://example.com/b".into(),
        history: None,
    };
    begin(&page, plan, &gate, &outcomes);
    assert!(page.calls().is_empty());
    release(&gate);
    assert_eq!(
        page.calls(),
        vec![Call::Load("https://example.com/b".into())]
    );
    assert_eq!(*outcomes.borrow(), vec![FirstLoadOutcome::Loaded]);
}

#[test]
fn a_gate_that_is_already_open_restores_at_once() {
    let page = Page::restoring();
    let outcomes: Outcomes = Rc::default();
    let ticket = page.slot.arm();
    let weak = Rc::downgrade(&page);
    let seen = outcomes.clone();
    begin_first_load(
        ticket,
        restored_plan(),
        move || weak.upgrade().map(Live),
        |run| run(),
        move |outcome| seen.borrow_mut().push(outcome),
    );
    assert_eq!(page.calls(), vec![Call::Restore(vec![1, 2, 3])]);
    assert_eq!(*outcomes.borrow(), vec![FirstLoadOutcome::Restored]);
    assert!(!page.slot.holds(ticket));
}

#[test]
fn closing_the_page_before_the_rules_drops_the_queued_restore() {
    let page = Page::restoring();
    let gate: Gate = Rc::default();
    let outcomes: Outcomes = Rc::default();
    begin(&page, restored_plan(), &gate, &outcomes);
    page.closed.set(true);
    release(&gate);
    assert!(page.calls().is_empty());
    assert_eq!(*outcomes.borrow(), vec![FirstLoadOutcome::Closed]);
}

#[test]
fn a_page_freed_before_the_rules_is_never_touched() {
    let page = Page::restoring();
    let gate: Gate = Rc::default();
    let outcomes: Outcomes = Rc::default();
    begin(&page, restored_plan(), &gate, &outcomes);
    let weak = Rc::downgrade(&page);
    drop(page);
    assert!(weak.upgrade().is_none());
    release(&gate);
    assert_eq!(*outcomes.borrow(), vec![FirstLoadOutcome::Closed]);
}

#[test]
fn a_newer_navigation_wins_over_the_queued_restore() {
    let page = Page::restoring();
    let gate: Gate = Rc::default();
    let outcomes: Outcomes = Rc::default();
    begin(&page, restored_plan(), &gate, &outcomes);
    page.navigate("https://example.com/newer");
    release(&gate);
    assert_eq!(
        page.calls(),
        vec![Call::Load("https://example.com/newer".into())]
    );
    assert_eq!(*outcomes.borrow(), vec![FirstLoadOutcome::Superseded]);
}

#[test]
fn stop_before_the_rules_cancels_the_queued_restore() {
    let page = Page::restoring();
    let gate: Gate = Rc::default();
    let outcomes: Outcomes = Rc::default();
    begin(&page, restored_plan(), &gate, &outcomes);
    page.slot.disarm();
    release(&gate);
    assert!(page.calls().is_empty());
    assert_eq!(*outcomes.borrow(), vec![FirstLoadOutcome::Superseded]);
}

#[test]
fn a_rearmed_page_ignores_the_older_queued_restore() {
    let page = Page::restoring();
    let gate: Gate = Rc::default();
    let outcomes: Outcomes = Rc::default();
    begin(&page, restored_plan(), &gate, &outcomes);
    let older: Vec<Box<dyn FnOnce()>> = std::mem::take(&mut *gate.borrow_mut());
    let newer_plan = FirstLoad {
        url: "https://example.com/newer".into(),
        history: None,
    };
    begin(&page, newer_plan, &gate, &outcomes);
    for run in older {
        run();
    }
    assert!(page.calls().is_empty());
    release(&gate);
    assert_eq!(
        page.calls(),
        vec![Call::Load("https://example.com/newer".into())]
    );
    assert_eq!(
        *outcomes.borrow(),
        vec![FirstLoadOutcome::Superseded, FirstLoadOutcome::Loaded]
    );
}

#[test]
fn history_cleared_while_waiting_loads_the_url_without_the_old_history() {
    let page = Page::restoring();
    let gate: Gate = Rc::default();
    let outcomes: Outcomes = Rc::default();
    begin(&page, restored_plan(), &gate, &outcomes);
    page.cleared_generation.set(Some(7));
    release(&gate);
    assert_eq!(
        page.calls(),
        vec![Call::Load("https://example.com/a".into())]
    );
    assert_eq!(*outcomes.borrow(), vec![FirstLoadOutcome::HistoryCleared]);
}

#[test]
fn the_gate_runs_a_queued_first_load_at_most_once() {
    let page = Page::restoring();
    let outcomes: Outcomes = Rc::default();
    let ticket = page.slot.arm();
    let weak = Rc::downgrade(&page);
    let seen = outcomes.clone();
    let mut kept: Option<Box<dyn FnOnce()>> = None;
    begin_first_load(
        ticket,
        restored_plan(),
        move || weak.upgrade().map(Live),
        |run| kept = Some(run),
        move |outcome| seen.borrow_mut().push(outcome),
    );
    let run = kept.expect("queued");
    run();
    let again = finish_first_load(&Live(page.clone()), ticket, restored_plan());
    assert_eq!(page.calls(), vec![Call::Restore(vec![1, 2, 3])]);
    assert_eq!(*outcomes.borrow(), vec![FirstLoadOutcome::Restored]);
    assert_eq!(again, FirstLoadOutcome::Superseded);
}

#[test]
fn every_interleaving_of_close_navigation_stop_and_the_rules_settles_on_one_owner() {
    #[derive(Clone, Copy, Debug)]
    enum Step {
        Rules,
        Close,
        Navigate,
        Stop,
        ClearHistory,
    }
    let steps = [
        Step::Rules,
        Step::Close,
        Step::Navigate,
        Step::Stop,
        Step::ClearHistory,
    ];
    let mut explored = 0;
    for order in permutations(&steps) {
        for restores in [false, true] {
            let page = Rc::new(Page::default());
            page.restores.set(restores);
            let gate: Gate = Rc::default();
            let outcomes: Outcomes = Rc::default();
            let ticket = begin(&page, restored_plan(), &gate, &outcomes);
            let mut before_rules = Vec::new();
            for step in &order {
                match step {
                    Step::Rules => {
                        assert!(page.calls().is_empty() || page.navigated.get());
                        release(&gate);
                        break;
                    }
                    Step::Close => page.closed.set(true),
                    Step::Navigate if !page.closed.get() => page.navigate("https://example.com/n"),
                    Step::Navigate => {}
                    Step::Stop => page.slot.disarm(),
                    Step::ClearHistory => page.cleared_generation.set(Some(7)),
                }
                before_rules.push(*step);
            }
            let outcome = outcomes.borrow()[0];
            let closed = before_rules.iter().any(|s| matches!(s, Step::Close));
            let superseded = before_rules
                .iter()
                .any(|s| matches!(s, Step::Navigate | Step::Stop));
            let cleared = before_rules.iter().any(|s| matches!(s, Step::ClearHistory));
            let expected = if closed {
                FirstLoadOutcome::Closed
            } else if superseded {
                FirstLoadOutcome::Superseded
            } else if cleared {
                FirstLoadOutcome::HistoryCleared
            } else if restores {
                FirstLoadOutcome::Restored
            } else {
                FirstLoadOutcome::RestoreFellBack
            };
            assert_eq!(outcome, expected, "{order:?} restores={restores}");
            let restored = page
                .calls()
                .iter()
                .any(|call| matches!(call, Call::Restore(_)));
            assert_eq!(
                restored,
                matches!(
                    outcome,
                    FirstLoadOutcome::Restored | FirstLoadOutcome::RestoreFellBack
                )
            );
            assert!(!page.slot.holds(ticket) || outcome == FirstLoadOutcome::Closed);
            explored += 1;
        }
    }
    assert_eq!(explored, 240);
}

fn permutations<T: Copy>(items: &[T]) -> Vec<Vec<T>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    let mut all = Vec::new();
    for (index, first) in items.iter().enumerate() {
        let mut rest = items.to_vec();
        rest.remove(index);
        for mut tail in permutations(&rest) {
            tail.insert(0, *first);
            all.push(tail);
        }
    }
    all
}
