#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExitClearAttempt {
    pub visit: u64,
    pub number: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExitClear {
    visit: u64,
    number: u64,
    left_visit: Option<u64>,
}

impl ExitClear {
    pub fn returned(&mut self) {
        self.visit = self.visit.wrapping_add(1);
    }

    pub fn switched(&mut self) {
        self.returned();
        self.number = self.number.wrapping_add(1);
    }

    pub fn begin_leaving(&mut self, enabled: bool) -> Option<ExitClearAttempt> {
        if !enabled || self.left_visit == Some(self.visit) {
            return None;
        }
        self.left_visit = Some(self.visit);
        Some(self.begin())
    }

    pub fn begin_launch(&mut self, enabled: bool, pending: bool) -> Option<ExitClearAttempt> {
        (enabled && pending).then(|| self.begin())
    }

    #[must_use]
    pub fn is_current(&self, attempt: ExitClearAttempt) -> bool {
        attempt.visit == self.visit && attempt.number == self.number
    }

    #[must_use]
    pub fn settles(&self, attempt: ExitClearAttempt, everything_gone: bool) -> bool {
        everything_gone && self.is_current(attempt)
    }

    fn begin(&mut self) -> ExitClearAttempt {
        self.number = self.number.wrapping_add(1);
        ExitClearAttempt {
            visit: self.visit,
            number: self.number,
        }
    }
}

#[cfg(kani)]
#[kani::proof]
fn only_the_newest_attempt_of_the_same_visit_settles() {
    let mut rules = ExitClear {
        visit: kani::any(),
        number: kani::any(),
        left_visit: kani::any(),
    };
    let Some(attempt) = rules.begin_launch(true, true) else {
        return;
    };
    assert!(rules.settles(attempt, true));
    assert!(!rules.settles(attempt, false));
    match kani::any::<u8>() % 3 {
        0 => rules.returned(),
        1 => rules.switched(),
        _ => {
            let _ = rules.begin_launch(true, true);
        }
    }
    assert!(!rules.settles(attempt, true));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Step {
        Visit,
        Leave,
        LeaveHalfway,
        LeaveThenReturnMidway,
        Killed,
        TurnOn,
        TurnOff,
    }

    const STEPS: [Step; 7] = [
        Step::Visit,
        Step::Leave,
        Step::LeaveHalfway,
        Step::LeaveThenReturnMidway,
        Step::Killed,
        Step::TurnOn,
        Step::TurnOff,
    ];

    #[derive(Default)]
    struct Phone {
        rules: ExitClear,
        enabled: bool,
        pending: bool,
        data: bool,
        clears: u32,
    }

    impl Phone {
        fn clear(&mut self) {
            self.clears += 1;
            self.data = false;
        }

        fn settle(&mut self, attempt: ExitClearAttempt, gone: bool) {
            if self.rules.settles(attempt, gone) {
                self.pending = false;
            }
        }

        fn visit(&mut self) {
            self.rules.returned();
            self.pending |= self.enabled;
            self.data = true;
        }

        fn take(&mut self, step: Step) {
            match step {
                Step::Visit => self.visit(),
                Step::Leave => {
                    if let Some(attempt) = self.rules.begin_leaving(self.enabled) {
                        self.clear();
                        self.settle(attempt, true);
                    }
                }
                Step::LeaveHalfway => {
                    if let Some(attempt) = self.rules.begin_leaving(self.enabled) {
                        self.clears += 1;
                        self.settle(attempt, false);
                    }
                }
                Step::LeaveThenReturnMidway => {
                    if let Some(attempt) = self.rules.begin_leaving(self.enabled) {
                        self.clear();
                        self.visit();
                        self.settle(attempt, true);
                    }
                }
                Step::Killed => {
                    self.rules = ExitClear::default();
                    if let Some(attempt) = self.rules.begin_launch(self.enabled, self.pending) {
                        self.clear();
                        self.settle(attempt, true);
                    }
                }
                Step::TurnOn => {
                    self.enabled = true;
                    self.pending = true;
                    self.rules.switched();
                }
                Step::TurnOff => {
                    self.enabled = false;
                    self.pending = false;
                    self.rules.switched();
                }
            }
        }
    }

    #[test]
    fn no_order_of_visits_exits_and_kills_keeps_an_old_session() {
        let mut orders = 0;
        for index in 0..STEPS.len().pow(6) {
            let mut phone = Phone::default();
            let mut rest = index;
            let mut taken = Vec::new();
            for _ in 0..6 {
                let step = STEPS[rest % STEPS.len()];
                rest /= STEPS.len();
                let clears = phone.clears;
                phone.take(step);
                taken.push(step);
                if phone.enabled && step == Step::Killed {
                    assert!(!phone.data, "{taken:?}");
                }
                if phone.enabled && phone.data {
                    assert!(phone.pending, "{taken:?}");
                }
                if !phone.enabled {
                    assert_eq!(phone.clears, clears, "{taken:?}");
                    assert!(!phone.pending, "{taken:?}");
                }
            }
            orders += 1;
        }
        assert_eq!(orders, 117_649);
    }

    #[test]
    fn leaving_twice_in_one_visit_clears_once() {
        let mut rules = ExitClear::default();
        rules.returned();
        assert!(rules.begin_leaving(true).is_some());
        assert_eq!(rules.begin_leaving(true), None);
        rules.returned();
        assert!(rules.begin_leaving(true).is_some());
    }

    #[test]
    fn a_finished_exit_leaves_nothing_for_the_next_launch() {
        let mut phone = Phone::default();
        for step in [Step::TurnOn, Step::Visit, Step::Leave, Step::Killed] {
            phone.take(step);
        }
        assert_eq!(phone.clears, 1);
    }

    #[test]
    fn turning_it_off_cancels_an_exit_that_is_still_waiting() {
        let mut rules = ExitClear::default();
        rules.returned();
        let attempt = rules.begin_leaving(true).unwrap();
        assert!(rules.is_current(attempt));
        rules.switched();
        assert!(!rules.is_current(attempt));
    }
}
