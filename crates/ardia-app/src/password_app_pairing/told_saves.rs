#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToldSaves {
    latest: u64,
    saved: u64,
    writing: Option<u64>,
}

impl ToldSaves {
    pub fn changed(&mut self) {
        self.latest = self.latest.saturating_add(1);
    }

    pub fn start(&mut self) -> Option<u64> {
        if self.writing.is_some() || self.saved >= self.latest {
            return None;
        }
        self.writing = Some(self.latest);
        self.writing
    }

    pub fn finished(&mut self, generation: u64, written: bool) {
        if self.writing != Some(generation) {
            return;
        }
        self.writing = None;
        if written {
            self.saved = self.saved.max(generation);
        }
    }

    #[cfg(any(test, kani))]
    pub fn unsaved(&self) -> bool {
        self.saved < self.latest
    }

    #[cfg(any(test, kani))]
    pub fn writing(&self) -> Option<u64> {
        self.writing
    }

    #[cfg(any(test, kani))]
    pub fn saved(&self) -> u64 {
        self.saved
    }

    #[cfg(any(test, kani))]
    pub fn latest(&self) -> u64 {
        self.latest
    }
}

#[cfg(any(test, kani))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Change,
    Start,
    Finish { written: bool },
    StaleFinish,
}

#[cfg(any(test, kani))]
pub const STEPS: [Step; 5] = [
    Step::Change,
    Step::Start,
    Step::Finish { written: true },
    Step::Finish { written: false },
    Step::StaleFinish,
];

#[cfg(any(test, kani))]
#[derive(Clone, Copy, Debug, Default)]
pub struct Model {
    pub saves: ToldSaves,
    pub on_disk: u64,
}

#[cfg(any(test, kani))]
impl Model {
    pub fn apply(&mut self, step: Step) {
        let before = self.saves;
        match step {
            Step::Change => self.saves.changed(),
            Step::Start => {
                if let Some(generation) = self.saves.start() {
                    assert!(before.writing().is_none(), "one write at a time");
                    assert!(generation > self.on_disk, "a write never goes back in time");
                    assert_eq!(generation, self.saves.latest());
                }
            }
            Step::Finish { written } => {
                if let Some(generation) = self.saves.writing() {
                    if written {
                        assert!(generation >= self.on_disk, "no stale overwrite");
                        self.on_disk = generation;
                    }
                    self.saves.finished(generation, written);
                    assert!(self.saves.writing().is_none());
                }
            }
            Step::StaleFinish => {
                let stale = self
                    .saves
                    .writing()
                    .map_or(self.saves.latest().wrapping_add(1), |g| g.wrapping_add(1));
                self.saves.finished(stale, true);
                assert_eq!(self.saves, before, "a stale answer changes nothing");
            }
        }
        self.check();
    }

    pub fn check(&self) {
        assert!(self.saves.saved() <= self.saves.latest());
        assert_eq!(self.saves.saved(), self.on_disk, "saved tracks the disk");
        assert!(
            self.saves
                .writing()
                .is_none_or(|g| g > self.saves.saved() && g <= self.saves.latest())
        );
        assert_eq!(self.saves.unsaved(), self.on_disk < self.saves.latest());
    }

    pub fn settle(&mut self) {
        for _ in 0..2 {
            self.apply(Step::Finish { written: true });
            self.apply(Step::Start);
        }
        self.apply(Step::Finish { written: true });
        assert!(!self.saves.unsaved(), "quiet saves always settle");
        assert_eq!(self.on_disk, self.saves.latest());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(model: Model, depth: usize, walked: &mut usize) {
        let mut settled = model;
        settled.settle();
        *walked += 1;
        if depth == 0 {
            return;
        }
        for step in STEPS {
            let mut next = model;
            next.apply(step);
            walk(next, depth - 1, walked);
        }
    }

    #[test]
    fn every_seven_step_mix_of_saves_never_overwrites_newer_and_always_settles() {
        let mut walked = 0;
        walk(Model::default(), 7, &mut walked);
        assert_eq!(
            walked,
            (0..=7).map(|depth| STEPS.len().pow(depth)).sum::<usize>()
        );
    }
}
