use std::cell::Cell;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedHistory {
    pub state: Vec<u8>,
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstLoad {
    pub url: String,
    pub history: Option<SavedHistory>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstLoadOutcome {
    Restored,
    RestoreFellBack,
    HistoryCleared,
    Loaded,
    Closed,
    Superseded,
}

pub trait FirstLoadTarget {
    fn owned(&self) -> bool;
    fn armed(&self, ticket: u64) -> bool;
    fn idle(&self) -> bool;
    fn disarm(&self);
    fn history_current(&self, generation: u64) -> bool;
    fn restore(&self, state: &[u8]) -> bool;
    fn load(&self, url: &str);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Back,
    Forward,
    Reload { from_origin: bool },
    LeaveError,
    ProceedThroughError,
}

pub trait StepTarget: FirstLoadTarget {
    fn step(&self, step: Step);
}

pub type PageHold = Box<dyn FnOnce(FirstLoadOutcome)>;

#[derive(Default)]
pub struct FirstLoadSlot {
    armed: Cell<u64>,
    page: Cell<Option<(u64, PageHold)>>,
}

impl FirstLoadSlot {
    pub fn arm(&self) -> u64 {
        let ticket = next_ticket();
        self.armed.set(ticket);
        self.answer_page(FirstLoadOutcome::Superseded);
        ticket
    }

    pub fn disarm(&self) {
        self.drop_own();
        self.answer_page(FirstLoadOutcome::Superseded);
    }

    pub fn drop_own(&self) {
        self.armed.set(0);
    }

    pub fn hold_page(&self, hold: PageHold) -> u64 {
        let ticket = next_ticket();
        self.drop_own();
        if let Some((_, older)) = self.page.replace(Some((ticket, hold))) {
            older(FirstLoadOutcome::Superseded);
        }
        ticket
    }

    pub fn take_page(&self, ticket: u64) -> Option<PageHold> {
        match self.page.take() {
            Some((held, hold)) if held == ticket => Some(hold),
            other => {
                self.page.set(other);
                None
            }
        }
    }

    pub fn close_page(&self) {
        self.answer_page(FirstLoadOutcome::Closed);
    }

    pub fn holding_page(&self) -> bool {
        let held = self.page.take();
        let holding = held.is_some();
        self.page.set(held);
        holding
    }

    fn answer_page(&self, outcome: FirstLoadOutcome) {
        if let Some((_, hold)) = self.page.take() {
            hold(outcome);
        }
    }

    pub fn holds(&self, ticket: u64) -> bool {
        ticket != 0 && self.armed.get() == ticket
    }

    pub fn waiting(&self) -> bool {
        self.armed.get() != 0
    }
}

impl Drop for FirstLoadSlot {
    fn drop(&mut self) {
        self.close_page();
    }
}

fn next_ticket() -> u64 {
    NEXT_TICKET.with(|next| {
        let ticket = next.get().wrapping_add(1).max(1);
        next.set(ticket);
        ticket
    })
}

pub fn waits_for_rules(url: &str) -> bool {
    !url.to_ascii_lowercase().starts_with("about:")
}

pub fn parks_until_adopted(url: &str, bound: bool) -> bool {
    !bound && waits_for_rules(url)
}

pub fn same_request(sent: &str, asked: &str) -> bool {
    sent.trim_end_matches('/') == asked.trim_end_matches('/')
}

pub const OWN_NAVIGATIONS_HELD: usize = 8;

#[derive(Debug)]
pub struct OwnNavigations<T> {
    sent: Vec<T>,
    restoring: bool,
}

impl<T> Default for OwnNavigations<T> {
    fn default() -> Self {
        Self {
            sent: Vec::new(),
            restoring: false,
        }
    }
}

impl<T> OwnNavigations<T> {
    pub fn sent(&mut self, navigation: T) {
        if self.sent.len() >= OWN_NAVIGATIONS_HELD {
            self.sent.remove(0);
        }
        self.sent.push(navigation);
    }

    pub fn restoring(&mut self) {
        self.restoring = true;
    }

    pub fn started_by_page(&mut self, ours: impl Fn(&T) -> bool) -> bool {
        if let Some(at) = self.sent.iter().position(ours) {
            self.sent.remove(at);
            return false;
        }
        !std::mem::take(&mut self.restoring)
    }
}

pub fn proceed_still_warning(showing: bool, error_url: Option<&str>, warning_url: &str) -> bool {
    showing && error_url == Some(warning_url)
}

thread_local! {
    static NEXT_TICKET: Cell<u64> = const { Cell::new(0) };
}

pub fn finish_first_load(
    target: &impl FirstLoadTarget,
    ticket: u64,
    plan: FirstLoad,
) -> FirstLoadOutcome {
    if !target.owned() {
        return FirstLoadOutcome::Closed;
    }
    if !target.armed(ticket) || !target.idle() {
        return FirstLoadOutcome::Superseded;
    }
    target.disarm();
    match plan.history {
        Some(history) if target.history_current(history.generation) => {
            if target.restore(&history.state) {
                FirstLoadOutcome::Restored
            } else {
                target.load(&plan.url);
                FirstLoadOutcome::RestoreFellBack
            }
        }
        Some(_) => {
            target.load(&plan.url);
            FirstLoadOutcome::HistoryCleared
        }
        None => {
            target.load(&plan.url);
            FirstLoadOutcome::Loaded
        }
    }
}

pub fn finish_navigation(
    target: &impl FirstLoadTarget,
    ticket: u64,
    url: &str,
) -> FirstLoadOutcome {
    finish_armed(target, ticket, |target| target.load(url))
}

pub fn finish_step(target: &impl StepTarget, ticket: u64, step: Step) -> FirstLoadOutcome {
    finish_armed(target, ticket, |target| target.step(step))
}

fn finish_armed<T: FirstLoadTarget>(
    target: &T,
    ticket: u64,
    send: impl FnOnce(&T),
) -> FirstLoadOutcome {
    if !target.owned() {
        return FirstLoadOutcome::Closed;
    }
    if !target.armed(ticket) {
        return FirstLoadOutcome::Superseded;
    }
    target.disarm();
    send(target);
    FirstLoadOutcome::Loaded
}

pub fn begin_first_load<T: FirstLoadTarget>(
    ticket: u64,
    plan: FirstLoad,
    resolve: impl FnOnce() -> Option<T> + 'static,
    gate: impl FnOnce(Box<dyn FnOnce()>),
    report: impl FnOnce(FirstLoadOutcome) + 'static,
) {
    behind_gate(resolve, gate, report, move |target| {
        finish_first_load(target, ticket, plan)
    });
}

pub fn begin_navigation<T: FirstLoadTarget>(
    ticket: u64,
    url: String,
    resolve: impl FnOnce() -> Option<T> + 'static,
    gate: impl FnOnce(Box<dyn FnOnce()>),
    report: impl FnOnce(FirstLoadOutcome) + 'static,
) {
    behind_gate(resolve, gate, report, move |target| {
        finish_navigation(target, ticket, &url)
    });
}

pub fn begin_step<T: StepTarget>(
    ticket: u64,
    step: Step,
    resolve: impl FnOnce() -> Option<T> + 'static,
    gate: impl FnOnce(Box<dyn FnOnce()>),
    report: impl FnOnce(FirstLoadOutcome) + 'static,
) {
    behind_gate(resolve, gate, report, move |target| {
        finish_step(target, ticket, step)
    });
}

pub fn begin_worker_load<T: FirstLoadTarget>(
    ticket: u64,
    url: String,
    resolve: impl FnOnce() -> Option<T> + 'static,
    gate: impl FnOnce(Box<dyn FnOnce()>),
    settle: impl FnOnce(FirstLoadOutcome, Option<T>) + 'static,
) {
    gate(Box::new(move || match resolve() {
        Some(target) => {
            let outcome = finish_navigation(&target, ticket, &url);
            let started = (outcome == FirstLoadOutcome::Loaded).then_some(target);
            settle(outcome, started);
        }
        None => settle(FirstLoadOutcome::Closed, None),
    }));
}

pub trait PageNavigationTarget {
    fn owned(&self) -> bool;
    fn take_held(&self, ticket: u64) -> Option<PageHold>;
}

pub fn begin_page_navigation<T: PageNavigationTarget>(
    ticket: u64,
    resolve: impl FnOnce() -> Option<T> + 'static,
    gate: impl FnOnce(Box<dyn FnOnce()>),
) {
    gate(Box::new(move || {
        let Some(target) = resolve() else {
            return;
        };
        let Some(hold) = target.take_held(ticket) else {
            return;
        };
        hold(if target.owned() {
            FirstLoadOutcome::Loaded
        } else {
            FirstLoadOutcome::Closed
        });
    }));
}

fn behind_gate<T: FirstLoadTarget>(
    resolve: impl FnOnce() -> Option<T> + 'static,
    gate: impl FnOnce(Box<dyn FnOnce()>),
    report: impl FnOnce(FirstLoadOutcome) + 'static,
    finish: impl FnOnce(&T) -> FirstLoadOutcome + 'static,
) {
    gate(Box::new(move || {
        let outcome = match resolve() {
            Some(target) => finish(&target),
            None => FirstLoadOutcome::Closed,
        };
        report(outcome);
    }));
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod page_tests;

#[cfg(kani)]
mod proofs {
    use super::*;

    const DISARMED: u8 = 1;
    const RESTORED: u8 = 2;
    const LOADED: u8 = 4;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Saved {
        Cleared,
        Restores,
        LeavesNoItem,
    }

    struct Model {
        owned: bool,
        armed: bool,
        idle: bool,
        saved: Saved,
        effects: Cell<u8>,
    }

    impl Model {
        fn did(&self, effect: u8) -> bool {
            self.effects.get() & effect != 0
        }

        fn note(&self, effect: u8) {
            self.effects.set(self.effects.get() | effect);
        }
    }

    impl StepTarget for Model {
        fn step(&self, _step: Step) {
            assert!(self.did(DISARMED));
            assert!(!self.did(LOADED));
            self.note(LOADED);
        }
    }

    impl FirstLoadTarget for Model {
        fn owned(&self) -> bool {
            self.owned
        }
        fn armed(&self, _ticket: u64) -> bool {
            self.armed && !self.did(DISARMED)
        }
        fn idle(&self) -> bool {
            self.idle && !self.did(RESTORED) && !self.did(LOADED)
        }
        fn disarm(&self) {
            self.note(DISARMED);
        }
        fn history_current(&self, _generation: u64) -> bool {
            self.saved != Saved::Cleared
        }
        fn restore(&self, _state: &[u8]) -> bool {
            assert!(self.did(DISARMED));
            self.note(RESTORED);
            self.saved == Saved::Restores
        }
        fn load(&self, _url: &str) {
            assert!(self.did(DISARMED));
            assert!(!self.did(LOADED));
            self.note(LOADED);
        }
    }

    #[kani::proof]
    fn a_first_load_runs_only_for_an_owned_armed_idle_page_and_never_restores_cleared_history() {
        let saved = match kani::any::<u8>() % 3 {
            0 => Saved::Cleared,
            1 => Saved::Restores,
            _ => Saved::LeavesNoItem,
        };
        let model = Model {
            owned: kani::any(),
            armed: kani::any(),
            idle: kani::any(),
            saved,
            effects: Cell::new(0),
        };
        let with_history: bool = kani::any();
        let plan = FirstLoad {
            url: String::new(),
            history: with_history.then(|| SavedHistory {
                state: Vec::new(),
                generation: 0,
            }),
        };
        let outcome = finish_first_load(&model, 1, plan);
        let live = model.owned && model.armed && model.idle;
        assert_eq!(model.did(RESTORED) || model.did(LOADED), live);
        assert_eq!(model.did(DISARMED), live);
        if model.did(RESTORED) {
            assert!(with_history && saved != Saved::Cleared);
        }
        if !model.owned {
            assert_eq!(outcome, FirstLoadOutcome::Closed);
        }
        let again = finish_first_load(
            &model,
            1,
            FirstLoad {
                url: String::new(),
                history: None,
            },
        );
        if model.owned {
            assert_eq!(again, FirstLoadOutcome::Superseded);
        }
    }

    #[kani::proof]
    fn a_queued_navigation_loads_once_and_only_for_an_owned_armed_page_idle_or_not() {
        let model = Model {
            owned: kani::any(),
            armed: kani::any(),
            idle: kani::any(),
            saved: Saved::Cleared,
            effects: Cell::new(0),
        };
        let outcome = finish_navigation(&model, 1, "");
        let live = model.owned && model.armed;
        assert_eq!(model.did(LOADED), live);
        assert_eq!(model.did(DISARMED), live);
        assert!(!model.did(RESTORED));
        assert_eq!(outcome == FirstLoadOutcome::Loaded, live);
        if !model.owned {
            assert_eq!(outcome, FirstLoadOutcome::Closed);
        }
        let again = finish_navigation(&model, 1, "");
        if model.owned {
            assert_eq!(again, FirstLoadOutcome::Superseded);
        }
    }

    #[kani::proof]
    fn a_queued_step_runs_once_only_for_an_owned_armed_page() {
        let model = Model {
            owned: kani::any(),
            armed: kani::any(),
            idle: kani::any(),
            saved: Saved::Cleared,
            effects: Cell::new(0),
        };
        let step = match kani::any::<u8>() % 5 {
            0 => Step::Back,
            1 => Step::Forward,
            2 => Step::Reload {
                from_origin: kani::any(),
            },
            3 => Step::LeaveError,
            _ => Step::ProceedThroughError,
        };
        let outcome = finish_step(&model, 1, step);
        let live = model.owned && model.armed;
        assert_eq!(model.did(LOADED), live);
        assert_eq!(model.did(DISARMED), live);
        assert!(!model.did(RESTORED));
        assert_eq!(outcome == FirstLoadOutcome::Loaded, live);
        if !model.owned {
            assert_eq!(outcome, FirstLoadOutcome::Closed);
        }
        if model.owned && !model.armed {
            assert_eq!(outcome, FirstLoadOutcome::Superseded);
        }
        let again = finish_step(&model, 1, step);
        if model.owned {
            assert_eq!(again, FirstLoadOutcome::Superseded);
        }
    }
}
