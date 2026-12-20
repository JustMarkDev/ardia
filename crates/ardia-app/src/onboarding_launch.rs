use ardia_ui::host::UtilityWindowKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct SavedOnboarding {
    pub completed: bool,
    pub at_intro: bool,
}

impl SavedOnboarding {
    pub fn of_record(record: &ardia_ui::OnboardingRecord) -> Self {
        Self {
            completed: record.completed,
            at_intro: record.step.as_deref().is_none_or(|step| step == "intro"),
        }
    }
}

pub fn wanted_at_boot(
    startup_wants: bool,
    saved: Option<SavedOnboarding>,
    has_saved_session: bool,
) -> bool {
    startup_wants
        && match saved {
            None => !has_saved_session,
            Some(saved) => !saved.completed,
        }
}

pub fn launch_window(
    wanted: bool,
    background: bool,
    saved: Option<SavedOnboarding>,
) -> Option<UtilityWindowKind> {
    if !wanted || background || saved.is_some_and(|saved| saved.completed) {
        return None;
    }
    Some(if saved.is_none_or(|saved| saved.at_intro) {
        UtilityWindowKind::Intro
    } else {
        UtilityWindowKind::Onboarding
    })
}

pub fn onboarding_takes_activation(
    intro_was_active: bool,
    onboarding_open: bool,
    background: bool,
) -> bool {
    intro_was_active && onboarding_open && !background
}

#[cfg(kani)]
#[kani::proof]
fn a_completed_onboarding_never_opens_again_at_launch() {
    let startup_wants: bool = kani::any();
    let has_saved_session: bool = kani::any();
    let background: bool = kani::any();
    let saved = SavedOnboarding {
        completed: true,
        at_intro: kani::any(),
    };
    let wanted = wanted_at_boot(startup_wants, Some(saved), has_saved_session);
    assert!(!wanted);
    let forced: bool = kani::any();
    assert!(launch_window(wanted || forced, background, Some(saved)).is_none());
}

#[cfg(kani)]
#[kani::proof]
fn the_intro_hands_activation_to_an_open_onboarding_window() {
    let intro_was_active: bool = kani::any();
    let onboarding_open: bool = kani::any();
    let background: bool = kani::any();
    let takes = onboarding_takes_activation(intro_was_active, onboarding_open, background);
    assert_eq!(takes, intro_was_active && onboarding_open && !background);
    if takes {
        assert!(!background && onboarding_open);
    }
}

#[cfg(kani)]
#[kani::proof]
fn an_unfinished_onboarding_reopens_on_every_foreground_launch() {
    let saved: Option<SavedOnboarding> = kani::any();
    let background: bool = kani::any();
    let opened = launch_window(true, background, saved);
    let unfinished = saved.is_none_or(|saved| !saved.completed);
    assert_eq!(opened.is_some(), unfinished && !background);
    if let Some(kind) = opened {
        assert!(matches!(
            kind,
            UtilityWindowKind::Intro | UtilityWindowKind::Onboarding
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Front {
        Intro,
        Onboarding,
        Browser,
        OtherApp,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Event {
        Launch { startup_wants: bool },
        HandOff,
        UserLeaves,
        IntroCloses,
        Complete,
        Quit,
    }

    #[derive(Clone, Copy, Debug, Default)]
    struct OpenWindows {
        intro: bool,
        onboarding: bool,
    }

    #[derive(Clone, Copy, Debug)]
    struct Model {
        background: bool,
        saved: Option<SavedOnboarding>,
        has_saved_session: bool,
        open: Option<OpenWindows>,
        front: Option<Front>,
    }

    impl Model {
        fn new(background: bool) -> Self {
            Model {
                background,
                saved: None,
                has_saved_session: false,
                open: None,
                front: None,
            }
        }

        fn running(self) -> bool {
            self.open.is_some()
        }

        fn intro_open(self) -> bool {
            self.open.is_some_and(|open| open.intro)
        }

        fn onboarding_open(self) -> bool {
            self.open.is_some_and(|open| open.onboarding)
        }

        fn windows(&mut self) -> &mut OpenWindows {
            self.open.get_or_insert_with(OpenWindows::default)
        }

        fn step(&mut self, event: Event) {
            match event {
                Event::Launch { startup_wants } if !self.running() => {
                    self.open = Some(OpenWindows::default());
                    self.front = Some(if self.background {
                        Front::OtherApp
                    } else {
                        Front::Browser
                    });
                    let wanted = wanted_at_boot(startup_wants, self.saved, self.has_saved_session);
                    match launch_window(wanted, self.background, self.saved) {
                        Some(UtilityWindowKind::Intro) => {
                            self.windows().intro = true;
                            self.front = Some(Front::Intro);
                            self.saved.get_or_insert(SavedOnboarding {
                                completed: false,
                                at_intro: true,
                            });
                        }
                        Some(UtilityWindowKind::Onboarding) => {
                            self.windows().onboarding = true;
                            self.front = Some(Front::Onboarding);
                        }
                        Some(other) => panic!("launch opened {other:?}"),
                        None => {}
                    }
                    self.has_saved_session = true;
                }
                Event::HandOff if self.intro_open() && !self.onboarding_open() => {
                    self.windows().onboarding = true;
                    if let Some(saved) = self.saved.as_mut() {
                        saved.at_intro = false;
                    }
                }
                Event::UserLeaves if self.running() => {
                    self.front = Some(Front::OtherApp);
                }
                Event::IntroCloses if self.intro_open() && self.onboarding_open() => {
                    let was_active = self.front == Some(Front::Intro);
                    self.windows().intro = false;
                    if was_active {
                        self.front = Some(Front::Browser);
                    }
                    if onboarding_takes_activation(
                        was_active,
                        self.onboarding_open(),
                        self.background,
                    ) {
                        self.front = Some(Front::Onboarding);
                    }
                }
                Event::Complete if self.onboarding_open() && !self.intro_open() => {
                    self.saved = Some(SavedOnboarding {
                        completed: true,
                        at_intro: false,
                    });
                    self.windows().onboarding = false;
                    if self.front == Some(Front::Onboarding) {
                        self.front = Some(Front::Browser);
                    }
                }
                Event::Quit if self.running() => {
                    self.open = None;
                    self.front = None;
                }
                _ => {}
            }
        }

        fn check(self, before: Model, event: Event, trace: &[Event]) {
            let intro_left = event == Event::IntroCloses
                && before.intro_open()
                && before.onboarding_open()
                && !self.intro_open();
            if self.saved.is_some_and(|saved| saved.completed) {
                assert!(
                    !self.onboarding_open() && !self.intro_open(),
                    "a completed onboarding left a window open after {trace:?}"
                );
            }
            if matches!(event, Event::Launch { .. })
                && before.saved.is_some_and(|saved| saved.completed)
            {
                assert!(
                    !self.onboarding_open() && !self.intro_open(),
                    "a relaunch after completing reopened onboarding: {trace:?}"
                );
            }
            if intro_left && before.front == Some(Front::Intro) && !self.background {
                assert_eq!(
                    self.front,
                    Some(Front::Onboarding),
                    "the browser covered onboarding when the intro left: {trace:?}"
                );
            }
            if event == Event::IntroCloses && before.front != Some(Front::Intro) {
                assert_eq!(
                    self.front, before.front,
                    "the intro took activation it didn't have: {trace:?}"
                );
            }
            if self.background {
                assert_ne!(self.front, Some(Front::Onboarding));
                assert_ne!(self.front, Some(Front::Intro));
            }
        }
    }

    const EVENTS: [Event; 7] = [
        Event::Launch {
            startup_wants: true,
        },
        Event::Launch {
            startup_wants: false,
        },
        Event::HandOff,
        Event::UserLeaves,
        Event::IntroCloses,
        Event::Complete,
        Event::Quit,
    ];

    fn walk(model: Model, trace: &mut Vec<Event>, depth: usize, visited: &mut usize) {
        *visited += 1;
        if depth == 0 {
            return;
        }
        for event in EVENTS {
            let mut next = model;
            next.step(event);
            trace.push(event);
            next.check(model, event, trace);
            walk(next, trace, depth - 1, visited);
            trace.pop();
        }
    }

    #[test]
    fn every_launch_handoff_and_completion_order_keeps_onboarding_in_front_until_done() {
        let mut visited = 0;
        for background in [false, true] {
            walk(Model::new(background), &mut Vec::new(), 7, &mut visited);
        }
        assert!(visited > 1_000_000, "walked {visited} states");
    }

    #[test]
    fn the_intro_closing_while_active_brings_onboarding_forward_on_a_first_launch() {
        let mut model = Model::new(false);
        for event in [
            Event::Launch {
                startup_wants: true,
            },
            Event::HandOff,
            Event::IntroCloses,
        ] {
            model.step(event);
        }
        assert_eq!(model.front, Some(Front::Onboarding));
        assert!(model.onboarding_open());
    }

    #[test]
    fn launch_decisions_cover_every_saved_record_and_flag() {
        let records = [
            None,
            Some(SavedOnboarding {
                completed: false,
                at_intro: true,
            }),
            Some(SavedOnboarding {
                completed: false,
                at_intro: false,
            }),
            Some(SavedOnboarding {
                completed: true,
                at_intro: true,
            }),
            Some(SavedOnboarding {
                completed: true,
                at_intro: false,
            }),
        ];
        for saved in records {
            for startup_wants in [false, true] {
                for has_saved_session in [false, true] {
                    for background in [false, true] {
                        let wanted = wanted_at_boot(startup_wants, saved, has_saved_session);
                        let opened = launch_window(wanted, background, saved);
                        let completed = saved.is_some_and(|saved| saved.completed);
                        let expected = (startup_wants
                            && !background
                            && !completed
                            && (saved.is_some() || !has_saved_session))
                            .then_some(match saved {
                                Some(SavedOnboarding {
                                    at_intro: false, ..
                                }) => UtilityWindowKind::Onboarding,
                                _ => UtilityWindowKind::Intro,
                            });
                        assert_eq!(
                            opened, expected,
                            "{saved:?} startup {startup_wants} session {has_saved_session} background {background}"
                        );
                        if completed {
                            assert_eq!(launch_window(true, background, saved), None);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_record_reads_as_at_intro_until_it_names_a_later_step() {
        let record = |step: Option<&str>| ardia_ui::OnboardingRecord {
            step: step.map(str::to_owned),
            ..ardia_ui::OnboardingRecord::default()
        };
        assert!(SavedOnboarding::of_record(&record(None)).at_intro);
        assert!(SavedOnboarding::of_record(&record(Some("intro"))).at_intro);
        assert!(!SavedOnboarding::of_record(&record(Some("source"))).at_intro);
    }
}
