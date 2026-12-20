use super::kinds::{Category, Kind};
use super::registry::{Began, Registry, SLOTS, Surface, Token};

const STEPS: usize = 4;

fn any_token(minted: &[Option<Token>; STEPS]) -> Option<Token> {
    let index: usize = kani::any();
    kani::assume(index < STEPS);
    minted[index]
}

#[kani::proof]
#[kani::unwind(18)]
fn every_expectation_ends_at_most_once_without_leaks() {
    let mut registry = Registry::new();
    let mut minted: [Option<Token>; STEPS] = [None; STEPS];
    let mut ends = [0u8; STEPS];
    let mut now: u64 = 1;
    for step in 0..STEPS {
        let before: [bool; STEPS] =
            core::array::from_fn(|i| minted[i].is_some_and(|token| registry.is_live(token)));
        let op: u8 = kani::any();
        kani::assume(op < 6);
        match op {
            0 => {
                let kind: usize = kani::any();
                kani::assume(kind < Kind::ALL.len());
                let window: u64 = kani::any();
                kani::assume(window < 3);
                let surface = Surface {
                    category: Category::Private,
                    window,
                };
                if let Began::New(token) = registry.expect(Kind::ALL[kind], surface, now) {
                    minted[step] = Some(token);
                }
            }
            1 => {
                if let Some(token) = any_token(&minted) {
                    registry.fulfil(token);
                }
            }
            2 => {
                if let Some(token) = any_token(&minted) {
                    registry.cancel(token);
                }
            }
            3 => {
                let by: u64 = kani::any();
                kani::assume(by <= 3_000_000_000);
                now += by;
                registry.tick(now, true, |_| {});
            }
            4 => {
                let window: u64 = kani::any();
                kani::assume(window < 3);
                registry.window_closed(window);
            }
            _ => {
                registry.consent_changed();
            }
        }
        for i in 0..STEPS {
            let live = minted[i].is_some_and(|token| registry.is_live(token));
            assert!(before[i] || !live || i == step);
            if before[i] && !live {
                ends[i] += 1;
            }
            assert!(ends[i] <= 1);
        }
        let tally = registry.tally();
        assert!(registry.live() <= SLOTS);
        assert!(tally.started == registry.live() as u64 + tally.ended());
    }
    let before: [bool; STEPS] =
        core::array::from_fn(|i| minted[i].is_some_and(|token| registry.is_live(token)));
    registry.consent_changed();
    assert!(registry.live() == 0);
    for i in 0..STEPS {
        if before[i] {
            ends[i] += 1;
        }
        assert!(minted[i].is_none() || ends[i] == 1);
    }
}
