use super::EngineMute;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Ask(bool),
    Reconcile,
    Reload,
    Deliver,
    Lose,
    Resync,
}

pub(crate) const STEPS: [Step; 7] = [
    Step::Ask(true),
    Step::Ask(false),
    Step::Reconcile,
    Step::Reload,
    Step::Deliver,
    Step::Lose,
    Step::Resync,
];

const QUEUE: usize = 8;

#[derive(Clone, Copy, Debug)]
struct Page {
    muted: bool,
    tagged: bool,
    tags_ardia_mutes: bool,
}

#[derive(Clone, Copy, Debug)]
struct Ardia {
    wanted: bool,
    held: bool,
    blind: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct World {
    page: Page,
    ardia: Ardia,
    mirror: EngineMute,
    reports: [bool; QUEUE],
    oldest: usize,
    queued: usize,
}

impl World {
    pub(crate) fn fresh(wanted: bool, tags_ardia_mutes: bool) -> Self {
        Self {
            page: Page {
                muted: false,
                tagged: false,
                tags_ardia_mutes,
            },
            ardia: Ardia {
                wanted,
                held: false,
                blind: false,
            },
            mirror: EngineMute::FRESH_PAGE,
            reports: [false; QUEUE],
            oldest: 0,
            queued: 0,
        }
    }

    pub(crate) fn plays_aloud_while_held(&self) -> bool {
        self.ardia.held && !self.page.muted
    }

    fn report(&mut self, muted: bool) {
        assert!(
            self.queued < QUEUE,
            "the model's report queue is sized for its depth"
        );
        self.reports[(self.oldest + self.queued) % QUEUE] = muted;
        self.queued += 1;
    }

    fn take_report(&mut self) -> Option<bool> {
        if self.queued == 0 {
            return None;
        }
        let report = self.reports[self.oldest];
        self.oldest = (self.oldest + 1) % QUEUE;
        self.queued -= 1;
        Some(report)
    }

    fn page_sets(&mut self, muted: bool) {
        if self.page.tags_ardia_mutes {
            self.page.tagged = true;
        }
        if self.page.muted != muted {
            self.page.muted = muted;
            self.report(muted);
        }
    }

    fn reconcile(&mut self) -> bool {
        let Some(muted) = self.mirror.to_send(self.ardia.wanted) else {
            return false;
        };
        self.page_sets(muted);
        self.mirror.sent(muted);
        true
    }

    pub(crate) fn step(&mut self, step: Step) {
        match step {
            Step::Ask(muted) => {
                self.ardia.wanted = muted;
                self.mirror.forget();
                self.reconcile();
                self.ardia.blind = false;
                self.ardia.held = muted;
                assert_eq!(
                    self.page.muted, muted,
                    "asking again always reaches the page"
                );
            }
            Step::Reconcile => {
                self.reconcile();
            }
            Step::Reload => {
                if self.page.muted && !self.page.tagged {
                    self.page.muted = false;
                    self.report(false);
                }
            }
            Step::Deliver => {
                if let Some(muted) = self.take_report() {
                    self.mirror.reported(muted);
                }
            }
            Step::Lose => {
                if self.take_report().is_some() {
                    self.ardia.blind = true;
                }
            }
            Step::Resync => {
                self.mirror.reported(self.page.muted);
                self.ardia.blind = false;
            }
        }
        if self.page.tags_ardia_mutes {
            assert!(
                !self.plays_aloud_while_held(),
                "a page that keeps Ardia's mute never plays a held tab aloud"
            );
        }
    }

    pub(crate) fn check_settles(mut self) {
        if self.ardia.blind {
            return;
        }
        let pending = self.queued;
        let mut sends = 0;
        for _ in 0..3 {
            while let Some(muted) = self.take_report() {
                self.mirror.reported(muted);
                sends += usize::from(self.reconcile());
            }
            if !self.reconcile() {
                break;
            }
            sends += 1;
        }
        assert_eq!(self.queued, 0, "settling drains every report");
        assert_eq!(
            self.page.muted, self.ardia.wanted,
            "the page settles on Ardia's mute"
        );
        assert!(sends <= pending + 1, "settling never ping-pongs the page");
    }
}
