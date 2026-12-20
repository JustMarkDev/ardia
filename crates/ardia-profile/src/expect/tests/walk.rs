use super::super::kinds::{Category, Kind};
use super::super::registry::{Began, Registry, SLOTS, Surface, Token};

#[derive(Clone, Copy, Debug)]
pub(super) enum Op {
    Expect(usize, u64),
    Fulfil(usize),
    Cancel(usize),
    Tick(u64),
    Close(u64),
    Consent,
}

pub(super) const OPS: [Op; 17] = [
    Op::Expect(0, 1),
    Op::Expect(1, 1),
    Op::Expect(2, 1),
    Op::Expect(0, 2),
    Op::Expect(1, 2),
    Op::Expect(2, 2),
    Op::Fulfil(0),
    Op::Fulfil(1),
    Op::Fulfil(2),
    Op::Cancel(0),
    Op::Cancel(1),
    Op::Cancel(2),
    Op::Tick(400_000_000),
    Op::Tick(2_000_000_000),
    Op::Close(1),
    Op::Close(2),
    Op::Consent,
];

#[derive(Clone)]
pub(super) struct World {
    registry: Registry,
    now: u64,
    minted: Vec<(Token, u8)>,
}

impl World {
    pub(super) fn new() -> Self {
        Self {
            registry: Registry::new(),
            now: 1,
            minted: Vec::new(),
        }
    }

    pub(super) fn apply(&mut self, op: Op) {
        let before: Vec<bool> = self
            .minted
            .iter()
            .map(|(token, _)| self.registry.is_live(*token))
            .collect();
        let mut stuck = 0;
        match op {
            Op::Expect(kind, window) => {
                let surface = Surface {
                    category: Category::Private,
                    window,
                };
                match self.registry.expect(Kind::ALL[kind], surface, self.now) {
                    Began::New(token) => {
                        assert!(self.minted.iter().all(|(seen, _)| *seen != token));
                        self.minted.push((token, 0));
                    }
                    Began::Already(token) => {
                        assert!(self.registry.is_live(token));
                    }
                    Began::Full => assert_eq!(self.registry.live(), SLOTS),
                }
            }
            Op::Fulfil(index) | Op::Cancel(index) => {
                if let Some((token, _)) = self.minted.get(index).copied() {
                    let was = self.registry.is_live(token);
                    let ended = match op {
                        Op::Fulfil(_) => self.registry.fulfil(token),
                        _ => self.registry.cancel(token),
                    };
                    assert_eq!(ended, was, "{op:?}");
                }
            }
            Op::Tick(by) => {
                self.now += by;
                self.registry.tick(self.now, true, |_| stuck += 1);
            }
            Op::Close(window) => {
                self.registry.window_closed(window);
            }
            Op::Consent => {
                self.registry.consent_changed();
            }
        }
        let mut ended_now = 0;
        for (index, was) in before.into_iter().enumerate() {
            let (token, ends) = &mut self.minted[index];
            let live = self.registry.is_live(*token);
            assert!(was || !live, "{op:?} brought an ended expectation back");
            if was && !live {
                *ends += 1;
                ended_now += 1;
            }
            assert!(*ends <= 1, "{op:?} ended an expectation twice");
        }
        if let Op::Tick(_) = op {
            assert_eq!(stuck, ended_now, "every stuck report ends exactly one");
        }
        self.check();
    }

    pub(super) fn check(&self) {
        let tally = self.registry.tally();
        let live = self.registry.live();
        assert!(live <= SLOTS);
        assert_eq!(tally.started, live as u64 + tally.ended());
        assert_eq!(tally.started, self.minted.len() as u64);
        let still = self
            .minted
            .iter()
            .filter(|(token, _)| self.registry.is_live(*token))
            .count();
        assert_eq!(still, live, "a live slot no token reaches is a leak");
    }

    pub(super) fn settle(mut self) {
        self.apply(Op::Consent);
        assert_eq!(self.registry.live(), 0);
        assert!(self.minted.iter().all(|(_, ends)| *ends == 1));
    }
}

fn walk(world: &World, depth: usize, visited: &mut u64) {
    *visited += 1;
    world.clone().settle();
    if depth == 0 {
        return;
    }
    for op in OPS {
        let mut next = world.clone();
        next.apply(op);
        walk(&next, depth - 1, visited);
    }
}

#[test]
fn every_expectation_ends_at_most_once_and_none_leak_across_every_interleaving() {
    let mut visited = 0;
    walk(&World::new(), 5, &mut visited);
    assert_eq!(visited, (0..=5).map(|depth| 17u64.pow(depth)).sum::<u64>());
}
