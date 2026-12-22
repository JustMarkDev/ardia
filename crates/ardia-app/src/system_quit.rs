#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum EngineAttempt {
    Numbered(u64),
    Unnumbered { request: u64 },
}

impl EngineAttempt {
    pub fn from_arg(arg: Option<&str>) -> Option<Self> {
        let Some(text) = arg else {
            return Some(Self::Unnumbered { request: 0 });
        };
        let (digits, unnumbered) =
            match text.strip_prefix(ardia_engine::events::UNNUMBERED_QUIT_PREFIX) {
                Some(digits) => (digits, true),
                None => (text, false),
            };
        let number = digits
            .parse::<u64>()
            .ok()
            .filter(|number| number.to_string() == digits)?;
        Some(if unnumbered {
            Self::Unnumbered { request: number }
        } else {
            Self::Numbered(number)
        })
    }

    pub fn arg(&self) -> Option<String> {
        match self {
            Self::Numbered(number) => Some(number.to_string()),
            Self::Unnumbered { request: 0 } => None,
            Self::Unnumbered { request } => Some(format!(
                "{}{request}",
                ardia_engine::events::UNNUMBERED_QUIT_PREFIX
            )),
        }
    }

    pub fn names_no_attempt(&self) -> bool {
        matches!(self, Self::Unnumbered { request: 0 })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SystemQuit {
    #[default]
    Idle,
    Asking {
        attempt: EngineAttempt,
        app: Option<u64>,
    },
    Saving {
        attempt: EngineAttempt,
        app: u64,
    },
    Answered {
        attempt: EngineAttempt,
        quit: bool,
    },
    ShuttingDown {
        attempt: Option<EngineAttempt>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnRequest {
    Replay,
    AnswerYes,
    Ask { superseded: Option<u64> },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ended {
    pub app: Option<u64>,
    pub leave_shutdown: bool,
}

impl SystemQuit {
    pub fn attempt(&self) -> Option<&EngineAttempt> {
        match self {
            Self::Asking { attempt, .. }
            | Self::Saving { attempt, .. }
            | Self::Answered { attempt, .. } => Some(attempt),
            Self::ShuttingDown { attempt } => attempt.as_ref(),
            Self::Idle => None,
        }
    }

    pub fn is_held(&self) -> bool {
        matches!(self, Self::Asking { .. } | Self::Saving { .. })
    }

    pub fn is_saving_for(&self, id: u64) -> bool {
        matches!(self, Self::Saving { app, .. } if *app == id)
    }

    pub fn requested(&mut self, attempt: EngineAttempt) -> OnRequest {
        if self.attempt() == Some(&attempt) {
            return OnRequest::Replay;
        }
        match self {
            Self::Saving { attempt: open, .. } => {
                *open = attempt;
                OnRequest::Replay
            }
            Self::ShuttingDown { .. } | Self::Answered { quit: true, .. } => {
                *self = Self::ShuttingDown {
                    attempt: Some(attempt),
                };
                OnRequest::AnswerYes
            }
            Self::Asking { app, .. } => {
                let superseded = *app;
                *self = Self::Asking { attempt, app: None };
                OnRequest::Ask { superseded }
            }
            Self::Idle | Self::Answered { .. } => {
                *self = Self::Asking { attempt, app: None };
                OnRequest::Ask { superseded: None }
            }
        }
    }

    pub fn bind_app(&mut self, id: u64) {
        if let Self::Asking { app: slot, .. } = self
            && slot.is_none()
        {
            *slot = Some(id);
        }
    }

    pub fn app_decided(&mut self, id: u64, quit: bool) -> Option<EngineAttempt> {
        match self {
            Self::Asking {
                attempt,
                app: Some(open),
            } if *open == id => {
                let attempt = attempt.clone();
                *self = if quit {
                    Self::Saving {
                        attempt: attempt.clone(),
                        app: id,
                    }
                } else {
                    Self::Answered {
                        attempt: attempt.clone(),
                        quit,
                    }
                };
                Some(attempt)
            }
            _ => None,
        }
    }

    pub fn saved(&mut self, id: u64) -> Option<EngineAttempt> {
        let Self::Saving { attempt, app } = self else {
            return None;
        };
        if *app != id {
            return None;
        }
        let attempt = attempt.clone();
        *self = Self::Answered {
            attempt: attempt.clone(),
            quit: true,
        };
        Some(attempt)
    }

    pub fn answer_refused(&mut self) -> Ended {
        match self {
            Self::Saving { .. } => self.cancelled(),
            Self::Answered { quit, .. } => {
                let ended = Ended {
                    app: None,
                    leave_shutdown: *quit,
                };
                *self = Self::Idle;
                ended
            }
            _ => Ended::default(),
        }
    }

    pub fn automatic_yes_refused(&mut self, engine_shutting_down: bool) -> Ended {
        let Self::ShuttingDown { attempt } = self else {
            return Ended::default();
        };
        if engine_shutting_down {
            *attempt = None;
            return Ended::default();
        }
        *self = Self::Idle;
        Ended {
            app: None,
            leave_shutdown: true,
        }
    }

    pub fn cancelled(&mut self) -> Ended {
        let ended = match self {
            Self::Asking { app, .. } => Ended {
                app: *app,
                leave_shutdown: false,
            },
            Self::Answered { quit, .. } => Ended {
                app: None,
                leave_shutdown: *quit,
            },
            Self::Saving { .. } | Self::ShuttingDown { .. } => Ended {
                app: None,
                leave_shutdown: true,
            },
            Self::Idle => Ended::default(),
        };
        *self = Self::Idle;
        ended
    }

    pub fn unanswered(&mut self, attempt: &EngineAttempt) -> Ended {
        let belongs = match self {
            Self::Asking { attempt: open, .. }
            | Self::Saving { attempt: open, .. }
            | Self::Answered { attempt: open, .. } => attempt.names_no_attempt() || open == attempt,
            Self::ShuttingDown { .. } | Self::Idle => false,
        };
        if belongs {
            self.cancelled()
        } else {
            Ended::default()
        }
    }

    pub fn will_shut_down(&mut self) -> Ended {
        let (attempt, app) = match self {
            Self::Saving { attempt, .. }
            | Self::Answered {
                attempt,
                quit: true,
            } => (Some(attempt.clone()), None),
            Self::ShuttingDown { attempt } => (attempt.clone(), None),
            Self::Asking { app, .. } => (None, *app),
            Self::Idle | Self::Answered { .. } => (None, None),
        };
        *self = Self::ShuttingDown { attempt };
        Ended {
            app,
            leave_shutdown: false,
        }
    }

    pub fn committed_by_app(&mut self) -> Ended {
        if matches!(
            self,
            Self::ShuttingDown { .. } | Self::Answered { quit: true, .. }
        ) {
            return Ended::default();
        }
        let app = match self {
            Self::Asking { app, .. } => *app,
            _ => None,
        };
        *self = Self::ShuttingDown { attempt: None };
        Ended {
            app,
            leave_shutdown: false,
        }
    }

    pub fn engine_holds(&mut self, open: Option<&EngineAttempt>) -> Ended {
        let stale = match self {
            Self::Asking { attempt, .. }
            | Self::Saving { attempt, .. }
            | Self::Answered {
                attempt,
                quit: false,
            } => open != Some(&*attempt),
            _ => false,
        };
        if stale {
            self.cancelled()
        } else {
            Ended::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: EngineAttempt = EngineAttempt::Numbered(1);
    const TWO: EngineAttempt = EngineAttempt::Numbered(2);

    #[test]
    fn attempt_ids_round_trip_only_in_canonical_form() {
        assert_eq!(
            EngineAttempt::from_arg(Some("~3")),
            Some(EngineAttempt::Unnumbered { request: 3 })
        );
        assert_eq!(
            EngineAttempt::from_arg(Some("7")),
            Some(EngineAttempt::Numbered(7))
        );
        for malformed in ["", "007", "-1", "x", "18446744073709551616"] {
            assert_eq!(
                EngineAttempt::from_arg(Some(malformed)),
                None,
                "{malformed}"
            );
        }
        assert_eq!(EngineAttempt::Numbered(7).arg().as_deref(), Some("7"));
        assert_eq!(
            EngineAttempt::Unnumbered { request: 3 }.arg().as_deref(),
            Some("~3")
        );
        assert_eq!(
            EngineAttempt::from_arg(None),
            Some(EngineAttempt::Unnumbered { request: 0 })
        );
    }

    #[test]
    fn a_question_answers_only_the_attempt_it_was_asked_for() {
        let mut quit = SystemQuit::default();
        assert_eq!(quit.requested(ONE), OnRequest::Ask { superseded: None });
        quit.bind_app(10);
        assert_eq!(quit.requested(ONE), OnRequest::Replay);
        assert_eq!(
            quit.unanswered(&ONE),
            Ended {
                app: Some(10),
                leave_shutdown: false
            }
        );
        assert_eq!(quit.requested(TWO), OnRequest::Ask { superseded: None });
        quit.bind_app(11);
        assert_eq!(
            quit.app_decided(10, true),
            None,
            "the old question answers nothing"
        );
        assert_eq!(quit.app_decided(11, true), Some(TWO));
    }

    #[test]
    fn a_notice_naming_one_unnumbered_quit_never_ends_another() {
        let mut quit = SystemQuit::default();
        quit.requested(EngineAttempt::Unnumbered { request: 2 });
        quit.bind_app(1);
        quit.unanswered(&EngineAttempt::Unnumbered { request: 1 });
        assert!(
            quit.is_held(),
            "only a notice that names no attempt ends any open quit, as in the engine's ledger"
        );
        quit.unanswered(&EngineAttempt::Unnumbered { request: 2 });
        assert_eq!(quit, SystemQuit::Idle);
    }

    #[test]
    fn a_numbered_answer_never_resolves_an_unnumbered_attempt() {
        let mut quit = SystemQuit::default();
        quit.requested(ONE);
        quit.bind_app(1);
        quit.unanswered(&TWO);
        assert!(quit.is_held(), "another attempt's notice changes nothing");
        quit.unanswered(&EngineAttempt::Unnumbered { request: 0 });
        assert_eq!(
            quit,
            SystemQuit::Idle,
            "a legacy notice ends whatever is open"
        );
        quit.requested(EngineAttempt::Unnumbered { request: 5 });
        assert_eq!(quit.requested(ONE), OnRequest::Ask { superseded: None });
    }

    #[test]
    fn a_resync_drops_a_question_the_engine_no_longer_holds() {
        let mut quit = SystemQuit::default();
        quit.requested(ONE);
        quit.bind_app(4);
        assert_eq!(quit.engine_holds(Some(&ONE)), Ended::default());
        assert_eq!(
            quit.engine_holds(None),
            Ended {
                app: Some(4),
                leave_shutdown: false
            }
        );
        assert_eq!(quit, SystemQuit::Idle);
        quit.requested(TWO);
        quit.bind_app(5);
        quit.app_decided(5, true);
        quit.saved(5);
        assert_eq!(
            quit.engine_holds(None),
            Ended::default(),
            "a yes the engine took settles the ledger and isn't stale"
        );
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Step {
        Asked(u64),
        Unanswered(u64),
        Cancelled,
        WillShutDown,
        AppSaysYes,
        Saved,
        AppSaysNo,
        AppCommits,
    }

    fn permutations(steps: &[Step]) -> Vec<Vec<Step>> {
        if steps.len() <= 1 {
            return vec![steps.to_vec()];
        }
        let mut all = Vec::new();
        for (index, first) in steps.iter().enumerate() {
            let mut rest = steps.to_vec();
            rest.remove(index);
            for mut tail in permutations(&rest) {
                tail.insert(0, *first);
                all.push(tail);
            }
        }
        all
    }

    fn run(order: &[Step]) {
        let mut quit = SystemQuit::default();
        let mut committed = false;
        let mut asking: Option<(u64, u64)> = None;
        let mut saving: Option<u64> = None;
        let mut next_app = 100;
        for step in order {
            match *step {
                Step::Asked(number) => {
                    let attempt = EngineAttempt::Numbered(number);
                    let replay = quit.attempt() == Some(&attempt);
                    let outcome = quit.requested(attempt);
                    if replay {
                        assert_eq!(outcome, OnRequest::Replay, "{order:?}");
                        continue;
                    }
                    if saving.is_some() {
                        assert_eq!(
                            outcome,
                            OnRequest::Replay,
                            "{order:?}: a newer request waits for the save under way"
                        );
                        assert_eq!(quit.attempt(), Some(&EngineAttempt::Numbered(number)));
                        assert!(quit.is_held(), "{order:?}");
                        continue;
                    }
                    assert_eq!(
                        outcome == OnRequest::AnswerYes,
                        committed,
                        "{order:?}: a request is approved unseen only while a commitment no later cancel undid stands"
                    );
                    if let OnRequest::Ask { .. } = outcome {
                        next_app += 1;
                        quit.bind_app(next_app);
                        asking = Some((number, next_app));
                    } else {
                        asking = None;
                    }
                }
                Step::Unanswered(number) => {
                    let before = quit.clone();
                    quit.unanswered(&EngineAttempt::Numbered(number));
                    if matches!(&before, SystemQuit::Asking { attempt, .. } | SystemQuit::Saving { attempt, .. } | SystemQuit::Answered { attempt, .. } if *attempt == EngineAttempt::Numbered(number))
                    {
                        if matches!(before, SystemQuit::Answered { quit: true, .. }) {
                            committed = false;
                        }
                        asking = None;
                        saving = None;
                    }
                }
                Step::Cancelled => {
                    let ended = quit.cancelled();
                    assert!(
                        ended.leave_shutdown || (saving.is_none() && !committed),
                        "{order:?}: a cancelled quit leaves the shutdown it began"
                    );
                    committed = false;
                    asking = None;
                    saving = None;
                }
                Step::WillShutDown => {
                    let ended = quit.will_shut_down();
                    assert_eq!(
                        ended.app,
                        asking.map(|(_, app)| app),
                        "{order:?}: a shutdown ends the open question"
                    );
                    committed = true;
                    asking = None;
                    saving = None;
                }
                Step::AppSaysYes | Step::AppSaysNo => {
                    let yes = *step == Step::AppSaysYes;
                    let answered = asking.and_then(|(number, app)| {
                        quit.app_decided(app, yes).inspect(|attempt| {
                            assert_eq!(*attempt, EngineAttempt::Numbered(number))
                        })
                    });
                    assert_eq!(answered.is_some(), asking.is_some(), "{order:?}");
                    if answered.is_some() && yes {
                        saving = asking.map(|(_, app)| app);
                    }
                    asking = None;
                }
                Step::Saved => {
                    let open = quit.attempt().cloned();
                    assert_eq!(quit.saved(next_app + 1), None, "{order:?}");
                    let answered = quit.saved(saving.unwrap_or(next_app));
                    assert_eq!(
                        answered,
                        open.filter(|_| saving.is_some()),
                        "{order:?}: a save answers the newest request, and only while the quit it ran for is open"
                    );
                    committed |= saving.take().is_some();
                }
                Step::AppCommits => {
                    let ended = quit.committed_by_app();
                    assert_eq!(
                        ended.app,
                        asking.map(|(_, app)| app).filter(|_| !committed),
                        "{order:?}: the app's own quit ends the open question"
                    );
                    committed = true;
                    asking = None;
                    saving = None;
                }
            }
            assert_eq!(
                quit.is_held(),
                asking.is_some() || saving.is_some(),
                "{order:?}: the app holds a quit exactly while it asks or saves"
            );
        }
    }

    #[test]
    fn every_order_of_the_reviewed_races_keeps_quit_answers_honest() {
        let scripts: &[&[Step]] = &[
            &[Step::WillShutDown, Step::Cancelled, Step::Asked(2)],
            &[
                Step::Asked(1),
                Step::AppSaysYes,
                Step::Cancelled,
                Step::Asked(2),
            ],
            &[
                Step::Asked(1),
                Step::AppSaysYes,
                Step::Saved,
                Step::Asked(2),
                Step::Cancelled,
            ],
            &[
                Step::Asked(1),
                Step::AppSaysYes,
                Step::Unanswered(1),
                Step::Asked(2),
                Step::AppSaysYes,
                Step::Saved,
            ],
            &[
                Step::Asked(1),
                Step::AppSaysYes,
                Step::WillShutDown,
                Step::Saved,
                Step::Asked(2),
            ],
            &[
                Step::Asked(1),
                Step::AppSaysYes,
                Step::AppCommits,
                Step::Saved,
                Step::Cancelled,
            ],
            &[
                Step::Asked(1),
                Step::Unanswered(1),
                Step::Asked(2),
                Step::AppSaysYes,
            ],
            &[
                Step::AppCommits,
                Step::Cancelled,
                Step::Asked(1),
                Step::AppSaysNo,
            ],
            &[
                Step::Asked(1),
                Step::WillShutDown,
                Step::Unanswered(1),
                Step::Cancelled,
                Step::Asked(2),
            ],
            &[
                Step::Asked(1),
                Step::AppSaysNo,
                Step::Asked(2),
                Step::Unanswered(2),
                Step::Asked(3),
            ],
        ];
        for script in scripts {
            for order in permutations(script) {
                run(&order);
            }
        }
    }
}
