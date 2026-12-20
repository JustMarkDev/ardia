pub const MAX_THUMB_SIDE: usize = 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub enum Flatness {
    #[default]
    Detailed,
    Flat,
    Black,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlatPreviews {
    pub(crate) blank: u64,
    pub(crate) black: u64,
}

impl FlatPreviews {
    pub fn note(&mut self, flatness: Flatness) {
        match flatness {
            Flatness::Detailed => {}
            Flatness::Flat => self.blank += 1,
            Flatness::Black => {
                self.blank += 1;
                self.black += 1;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    Found { missing: usize, flat: FlatPreviews },
    Failed,
}

#[derive(Debug)]
pub struct Tally {
    pending: usize,
    missing: usize,
    flat: FlatPreviews,
    settled: bool,
}

impl Tally {
    pub fn new(asked: usize) -> Self {
        Self {
            pending: asked,
            missing: 0,
            flat: FlatPreviews::default(),
            settled: false,
        }
    }

    pub fn arrive(&mut self, got: Option<Flatness>) -> Option<Settled> {
        if self.settled || self.pending == 0 {
            return None;
        }
        match got {
            Some(flatness) => self.flat.note(flatness),
            None => self.missing += 1,
        }
        self.pending -= 1;
        (self.pending == 0).then(|| self.settle())
    }

    pub fn fail(&mut self) -> Option<Settled> {
        if self.settled {
            return None;
        }
        self.settled = true;
        self.pending = 0;
        Some(Settled::Failed)
    }

    pub fn abandon(&mut self) -> Option<Settled> {
        if self.settled {
            return None;
        }
        self.missing += self.pending;
        self.pending = 0;
        Some(self.settle())
    }

    #[cfg(any(test, kani))]
    pub fn settled(&self) -> bool {
        self.settled
    }

    fn settle(&mut self) -> Settled {
        self.settled = true;
        Settled::Found {
            missing: self.missing,
            flat: self.flat,
        }
    }
}

#[derive(Debug, Default)]
pub struct Rounds {
    generation: u64,
    loading: bool,
}

impl Rounds {
    pub fn begin(&mut self, stale: bool, overdue: bool) -> Option<u64> {
        if self.loading && overdue {
            self.clear();
        }
        if self.loading || !stale {
            return None;
        }
        self.loading = true;
        Some(self.generation)
    }

    pub fn finish(&mut self, generation: u64) -> bool {
        if !self.loading || self.generation != generation {
            return false;
        }
        self.loading = false;
        true
    }

    pub fn is_current(&self, generation: u64) -> bool {
        self.generation == generation
    }

    #[cfg(any(test, kani))]
    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn clear(&mut self) {
        self.loading = false;
        self.generation = self.generation.wrapping_add(1);
    }
}

pub fn thumb_size(width: f64, content_width: f64, content_height: f64) -> (usize, usize) {
    let most = MAX_THUMB_SIDE as f64;
    let wide = if width.is_finite() {
        width.floor().clamp(1.0, most)
    } else {
        1.0
    };
    let sized = |side: f64| side.is_finite() && side > 0.0;
    let high = if sized(content_width) && sized(content_height) {
        let ratio = content_height / content_width;
        if ratio.is_finite() {
            (wide * ratio).round().clamp(1.0, most)
        } else {
            most
        }
    } else {
        wide
    };
    (wide as usize, high as usize)
}

#[cfg(any(test, kani))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Begin,
    Overdue,
    Shot,
    Missing,
    Fail,
    Drop,
    Clear,
}

#[cfg(any(test, kani))]
pub const STEPS: [Step; 7] = [
    Step::Begin,
    Step::Overdue,
    Step::Shot,
    Step::Missing,
    Step::Fail,
    Step::Drop,
    Step::Clear,
];

#[cfg(any(test, kani))]
const MOST_LIVE: usize = 8;

#[cfg(any(test, kani))]
fn settle_live(rounds: &mut Rounds, asked: usize, generation: u64, outcome: Option<Settled>) {
    let outcome = outcome.expect("a live round settles");
    if let Settled::Found { missing, flat } = outcome {
        assert!(missing <= asked);
        assert!(flat.blank as usize + missing <= asked);
        assert!(flat.black <= flat.blank);
    }
    let current = rounds.is_current(generation);
    assert_eq!(rounds.finish(generation), current);
    assert!(!current || !rounds.loading());
}

#[cfg(any(test, kani))]
pub fn check_round(asked: usize, steps: &[Step]) {
    assert!(steps.len() < MOST_LIVE);
    let mut rounds = Rounds::default();
    let mut live: [Option<(u64, Tally)>; MOST_LIVE] = Default::default();
    let mut began = 0usize;
    let mut settles = 0usize;
    for step in steps {
        match step {
            Step::Begin | Step::Overdue => {
                let before = rounds.loading();
                let overdue = *step == Step::Overdue;
                match rounds.begin(true, overdue) {
                    Some(generation) => {
                        assert!(!before || overdue);
                        assert!(rounds.is_current(generation));
                        assert!(rounds.loading());
                        live[began] = Some((generation, Tally::new(asked)));
                        began += 1;
                    }
                    None => assert!(before && !overdue),
                }
            }
            Step::Shot | Step::Missing | Step::Fail => {
                let Some(slot) = live.iter().rposition(Option::is_some) else {
                    continue;
                };
                let (generation, tally) = live[slot].as_mut().expect("live");
                let outcome = match step {
                    Step::Shot => tally.arrive(Some(Flatness::Flat)),
                    Step::Missing => tally.arrive(None),
                    _ => tally.fail(),
                };
                if outcome.is_some() {
                    let generation = *generation;
                    settle_live(&mut rounds, asked, generation, outcome);
                    settles += 1;
                    live[slot] = None;
                }
            }
            Step::Drop => {
                let Some(slot) = live.iter().position(Option::is_some) else {
                    continue;
                };
                let (generation, mut tally) = live[slot].take().expect("live");
                settle_live(&mut rounds, asked, generation, tally.abandon());
                settles += 1;
            }
            Step::Clear => {
                rounds.clear();
                assert!(!rounds.loading());
            }
        }
        let mut current = 0usize;
        let mut open = 0usize;
        for (generation, tally) in live.iter().flatten() {
            assert!(!tally.settled());
            open += 1;
            if rounds.is_current(*generation) {
                current += 1;
            }
        }
        assert!(current <= 1);
        assert_eq!(rounds.loading(), current == 1);
        assert_eq!(settles + open, began);
    }
    for slot in live.iter_mut() {
        if let Some((generation, mut tally)) = slot.take() {
            settle_live(&mut rounds, asked, generation, tally.abandon());
            settles += 1;
        }
    }
    assert_eq!(settles, began);
    assert!(!rounds.loading());
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(9)]
fn every_round_settles_once_and_never_strands_loading() {
    let asked: u8 = kani::any();
    kani::assume(asked <= 2);
    let picks: [u8; 4] = kani::any();
    let mut steps = [Step::Begin; 4];
    for (slot, pick) in steps.iter_mut().zip(picks) {
        kani::assume((pick as usize) < STEPS.len());
        *slot = STEPS[pick as usize];
    }
    check_round(asked as usize, &steps);
}

#[cfg(kani)]
#[kani::proof]
fn thumbnails_stay_inside_the_bounds() {
    let (wide, high) = thumb_size(kani::any(), kani::any(), kani::any());
    assert!((1..=MAX_THUMB_SIDE).contains(&wide));
    assert!((1..=MAX_THUMB_SIDE).contains(&high));
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(6)]
fn late_answers_from_a_cleared_round_change_nothing() {
    let mut rounds = Rounds::default();
    let old = rounds.begin(true, false).unwrap();
    if kani::any() {
        rounds.clear();
    } else {
        assert!(rounds.begin(true, false).is_none());
        let replaced = rounds.begin(true, true);
        assert!(replaced.is_some());
        assert!(rounds.finish(replaced.unwrap()));
    }
    let fresh: bool = kani::any();
    let current = if fresh {
        rounds.begin(true, false)
    } else {
        None
    };
    assert!(!rounds.finish(old));
    assert!(!rounds.is_current(old));
    assert_eq!(rounds.loading(), current.is_some());
    if let Some(current) = current {
        assert!(rounds.finish(current));
    }
    let mut tally = Tally::new(kani::any::<u8>() as usize % 4);
    let first = tally.abandon();
    assert!(first.is_some());
    assert!(tally.arrive(kani::any()).is_none());
    assert!(tally.fail().is_none());
    assert!(tally.abandon().is_none());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(depth: usize, steps: &mut Vec<Step>, visit: &mut dyn FnMut(&[Step])) {
        visit(steps);
        if depth == 0 {
            return;
        }
        for step in STEPS {
            steps.push(step);
            walk(depth - 1, steps, visit);
            steps.pop();
        }
    }

    #[test]
    fn every_reachable_round_settles_once_and_never_strands_loading() {
        let mut runs = 0usize;
        for asked in 0..=3 {
            walk(6, &mut Vec::new(), &mut |steps| {
                check_round(asked, steps);
                runs += 1;
            });
        }
        assert_eq!(runs, 4 * (0..=6).map(|d| 7usize.pow(d)).sum::<usize>());
    }

    #[test]
    fn a_tally_counts_missing_and_flat_previews_and_settles_on_the_last() {
        let mut tally = Tally::new(3);
        assert_eq!(tally.arrive(Some(Flatness::Black)), None);
        assert_eq!(tally.arrive(None), None);
        assert_eq!(
            tally.arrive(Some(Flatness::Detailed)),
            Some(Settled::Found {
                missing: 1,
                flat: FlatPreviews { blank: 1, black: 1 }
            })
        );
        assert_eq!(tally.arrive(None), None);
        assert_eq!(tally.abandon(), None);
    }

    #[test]
    fn an_abandoned_tally_counts_the_unanswered_as_missing() {
        let mut tally = Tally::new(4);
        tally.arrive(Some(Flatness::Flat));
        assert_eq!(
            tally.abandon(),
            Some(Settled::Found {
                missing: 3,
                flat: FlatPreviews { blank: 1, black: 0 }
            })
        );
        let mut failed = Tally::new(2);
        assert_eq!(failed.fail(), Some(Settled::Failed));
        assert_eq!(failed.abandon(), None);
    }

    #[test]
    fn a_round_finishes_once_and_a_cleared_round_never_finishes() {
        let mut rounds = Rounds::default();
        assert_eq!(rounds.begin(false, false), None);
        let first = rounds.begin(true, false).expect("first round");
        assert_eq!(rounds.begin(true, false), None, "one round at a time");
        assert!(rounds.finish(first));
        assert!(!rounds.finish(first), "a round finishes once");
        let second = rounds.begin(true, false).expect("second round");
        rounds.clear();
        assert!(!rounds.loading());
        assert!(!rounds.finish(second));
        let third = rounds.begin(true, false).expect("a round after clearing");
        assert_ne!(second, third);
        assert!(!rounds.finish(second));
        assert!(rounds.loading());
        assert!(rounds.finish(third));
        let stuck = rounds
            .begin(true, false)
            .expect("a round that never answers");
        let replaced = rounds
            .begin(true, true)
            .expect("an overdue round gives way to a new one");
        assert_ne!(stuck, replaced);
        assert!(
            !rounds.finish(stuck),
            "the stuck round's late answer changes nothing"
        );
        assert!(rounds.finish(replaced));
    }

    #[test]
    fn thumbnail_sizes_follow_the_content_and_stay_bounded() {
        assert_eq!(thumb_size(320.0, 1920.0, 1080.0), (320, 180));
        assert_eq!(thumb_size(320.9, 100.0, 100.0), (320, 320));
        assert_eq!(thumb_size(320.0, 0.0, 1080.0), (320, 320));
        assert_eq!(thumb_size(0.2, 1920.0, 1080.0), (1, 1));
        assert_eq!(thumb_size(1e12, 1920.0, 1080.0), (MAX_THUMB_SIDE, 576));
        assert_eq!(thumb_size(400.0, 1.0, 1e9), (400, MAX_THUMB_SIDE));
        assert_eq!(thumb_size(f64::NAN, f64::NAN, f64::INFINITY), (1, 1));
        assert_eq!(thumb_size(f64::INFINITY, 10.0, 10.0), (1, 1));
        assert_eq!(thumb_size(200.0, f64::INFINITY, 10.0), (200, 200));
        assert_eq!(
            thumb_size(200.0, f64::MIN_POSITIVE, f64::MAX),
            (200, MAX_THUMB_SIDE)
        );
        assert_eq!(thumb_size(200.0, 0.0, 0.0), (200, 200));
        assert_eq!(thumb_size(-5.0, 10.0, -10.0), (1, 1));
    }
}
