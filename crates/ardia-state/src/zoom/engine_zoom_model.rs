use super::{in_range, reported, resynced, same, to_send};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Step {
    UserZoom(f64),
    Reconcile,
    PageZoom(f64),
    Deliver,
    Lose,
    Resync,
}

pub(crate) const STEPS: [Step; 10] = [
    Step::UserZoom(1.5),
    Step::UserZoom(2.0),
    Step::Reconcile,
    Step::PageZoom(2.0),
    Step::PageZoom(3.0),
    Step::PageZoom(0.1),
    Step::PageZoom(7.0),
    Step::Deliver,
    Step::Lose,
    Step::Resync,
];

const QUEUE: usize = 8;

#[derive(Clone, Copy, Debug)]
pub(crate) struct World {
    engine: f64,
    wanted: f64,
    applied: f64,
    unsent: Option<f64>,
    blind: bool,
    reports: [f64; QUEUE],
    oldest: usize,
    queued: usize,
}

impl World {
    pub(crate) fn fresh() -> Self {
        Self {
            engine: 1.0,
            wanted: 1.0,
            applied: 1.0,
            unsent: None,
            blind: false,
            reports: [0.0; QUEUE],
            oldest: 0,
            queued: 0,
        }
    }

    fn report(&mut self, zoom: f64) {
        assert!(
            self.queued < QUEUE,
            "the model's report queue is sized for its depth"
        );
        self.reports[(self.oldest + self.queued) % QUEUE] = zoom;
        self.queued += 1;
    }

    fn take_report(&mut self) -> Option<f64> {
        if self.queued == 0 {
            return None;
        }
        let report = self.reports[self.oldest];
        self.oldest = (self.oldest + 1) % QUEUE;
        self.queued -= 1;
        Some(report)
    }

    fn adopt(&mut self, adopted: Option<f64>) {
        if let Some(zoom) = adopted {
            assert!(in_range(zoom), "Ardia only adopts a zoom inside its range");
            self.wanted = zoom;
            self.unsent = None;
        }
    }

    fn page_sets(&mut self, zoom: f64) -> bool {
        if same(self.engine, zoom) {
            return false;
        }
        self.engine = zoom;
        self.report(zoom);
        true
    }

    fn reconcile(&mut self) -> bool {
        let Some(zoom) = to_send(self.wanted, self.applied) else {
            return false;
        };
        self.page_sets(zoom);
        self.applied = zoom;
        self.unsent = None;
        true
    }

    pub(crate) fn step(&mut self, step: Step) {
        match step {
            Step::UserZoom(zoom) => {
                self.wanted = zoom;
                self.unsent = Some(zoom);
            }
            Step::Reconcile => {
                self.reconcile();
            }
            Step::PageZoom(zoom) => {
                if self.page_sets(zoom) {
                    self.unsent = None;
                }
            }
            Step::Deliver => {
                if let Some(zoom) = self.take_report() {
                    let adopted = reported(&mut self.applied, Some(self.wanted), zoom);
                    self.adopt(adopted);
                }
            }
            Step::Lose => {
                if self.take_report().is_some() {
                    self.blind = true;
                }
            }
            Step::Resync => {
                let adopted = resynced(&mut self.applied, Some(self.wanted), self.engine);
                self.adopt(adopted);
                self.blind = false;
                assert!(
                    same(self.applied, self.engine),
                    "a resync refreshes Ardia's record of the engine zoom"
                );
                if let Some(zoom) = self.unsent {
                    assert!(
                        same(self.wanted, zoom),
                        "a resync never drops a zoom Ardia has not sent yet"
                    );
                }
                if self.queued == 0 && in_range(self.engine) && self.unsent.is_none() {
                    assert!(
                        same(self.wanted, self.engine),
                        "a resync adopts the engine zoom whose report was lost"
                    );
                }
            }
        }
        assert!(in_range(self.wanted), "Ardia's zoom stays inside its range");
    }

    pub(crate) fn check_settles(mut self) {
        if self.blind {
            return;
        }
        let pending = self.queued;
        let mut sends = 0;
        for _ in 0..QUEUE {
            while let Some(zoom) = self.take_report() {
                let adopted = reported(&mut self.applied, Some(self.wanted), zoom);
                self.adopt(adopted);
                sends += usize::from(self.reconcile());
            }
            if !self.reconcile() {
                break;
            }
            sends += 1;
        }
        assert_eq!(self.queued, 0, "settling drains every report");
        assert!(
            same(self.engine, self.wanted),
            "the engine settles on Ardia's zoom"
        );
        assert!(
            same(self.applied, self.engine),
            "Ardia's record matches the engine"
        );
        assert!(sends <= pending + 1, "settling never ping-pongs the page");
    }
}
