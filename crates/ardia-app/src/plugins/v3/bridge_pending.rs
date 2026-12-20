const CAPACITY: usize = 2;

#[derive(Default)]
struct Table {
    generation: u8,
    pending: [Option<usize>; CAPACITY],
    outcomes: [u8; 5],
}

impl Table {
    fn submit(&mut self, id: usize) {
        if let Some(slot) = self.pending.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(id);
        } else {
            self.outcomes[id] = 1;
        }
    }

    fn retire(&mut self, generation: u8) {
        if self.generation != generation {
            return;
        }
        for slot in &mut self.pending {
            if let Some(id) = slot.take() {
                assert_eq!(self.outcomes[id], 0);
                self.outcomes[id] = 3;
            }
        }
        self.generation += 1;
        assert_eq!(self.pending, [None; CAPACITY]);
    }

    fn reply(&mut self, generation: u8, id: usize) {
        if self.generation == generation && self.pending.contains(&Some(id)) {
            self.pending.iter_mut().for_each(|slot| {
                if *slot == Some(id) {
                    *slot = None;
                }
            });
            assert_eq!(self.outcomes[id], 0);
            self.outcomes[id] = 2;
        }
    }
}

pub(super) fn outcomes(mut trace: u16) -> [u8; 5] {
    let mut table = Table::default();
    let mut last = 0;
    let mut submitted = 0;
    for step in 0..5 {
        let current = table.generation;
        match trace % 5 {
            0 => {
                table.submit(step);
                submitted += 1;
                last = step;
            }
            1 => table.reply(current, last),
            2 => table.retire(current),
            3 => table.reply(current.wrapping_sub(1), last),
            _ => table.retire(current.wrapping_sub(1)),
        }
        trace /= 5;
        let live = table.pending.iter().flatten().count();
        let settled = table.outcomes.iter().filter(|value| **value != 0).count();
        assert!(live <= CAPACITY);
        assert_eq!(live + settled, submitted);
    }
    table.retire(table.generation);
    assert_eq!(
        table.outcomes.iter().filter(|value| **value != 0).count(),
        submitted
    );
    table.outcomes
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(7)]
fn bounded_requests_settle_on_retirement() {
    outcomes(kani::any());
}
