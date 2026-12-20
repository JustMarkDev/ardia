#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseSide {
    Above,
    Below,
}

#[must_use]
pub fn after_close<T>(
    remaining: &[T],
    gap: usize,
    preferred: CloseSide,
    group_distance: impl Fn(&T) -> usize,
    visible: impl Fn(&T) -> bool,
) -> Option<&T> {
    let (above, below) = remaining.split_at(gap.min(remaining.len()));
    let above = above.iter().rev();
    let below = below.iter();
    match preferred {
        CloseSide::Above => nearest_visible(above.chain(below), group_distance, visible),
        CloseSide::Below => nearest_visible(below.chain(above), group_distance, visible),
    }
}

fn nearest_visible<'a, T>(
    order: impl Iterator<Item = &'a T>,
    group_distance: impl Fn(&T) -> usize,
    visible: impl Fn(&T) -> bool,
) -> Option<&'a T> {
    let mut nearest = None;
    let mut best = None;
    let mut distance = None;
    for tab in order {
        nearest.get_or_insert(tab);
        let rank = group_distance(tab);
        if distance.is_none_or(|prior| rank < prior) && visible(tab) {
            if rank == 0 {
                return Some(tab);
            }
            best = Some(tab);
            distance = Some(rank);
        }
    }
    best.or(nearest)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReopenFallback {
    First,
    Last,
}

#[must_use]
pub fn after_reopen<'a, T>(
    reopened: &'a [T],
    active_pin: Option<&'a T>,
    selected: Option<&'a T>,
    fallback: ReopenFallback,
) -> Option<&'a T> {
    active_pin.or(selected).or_else(|| match fallback {
        ReopenFallback::First => reopened.first(),
        ReopenFallback::Last => reopened.last(),
    })
}

#[cfg(any(test, kani))]
fn check_order(tabs: &[(usize, u8)], gap: usize, side: CloseSide) {
    let expected = tabs.iter().reduce(|best, candidate| {
        let &(index, rank) = candidate;
        let &(best_index, best_rank) = best;
        let wins = if rank != best_rank {
            rank != 0 && (best_rank == 0 || rank < best_rank)
        } else if (index < gap) != (best_index < gap) {
            (index < gap) == (side == CloseSide::Above)
        } else if index < gap {
            index > best_index
        } else {
            index < best_index
        };
        if wins { candidate } else { best }
    });
    let actual = after_close(
        tabs,
        gap,
        side,
        |&(_, rank)| match rank {
            0 => 0,
            _ => usize::from(rank) - 1,
        },
        |&(_, rank)| rank != 0,
    );
    assert_eq!(actual, expected);
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(6)]
fn close_selection_matches_rank_order() {
    let [a, b, c]: [u8; 3] = kani::any();
    let tabs = [(0, a), (1, b), (2, c)];
    let side = if kani::any() {
        CloseSide::Above
    } else {
        CloseSide::Below
    };
    check_order(&tabs, kani::any(), side);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_gap_direction_visibility_and_group_distance() {
        check_order(&[(0, 140), (1, 128), (2, 0)], 1, CloseSide::Above);
        for n in 0..=u8::MAX {
            let tabs = [0, 1, 2, 3].map(|i| (i, (n >> (2 * i)) & 3));
            for len in 0..=tabs.len() {
                for gap in 0..=len + 1 {
                    for side in [CloseSide::Above, CloseSide::Below] {
                        check_order(&tabs[..len], gap, side);
                    }
                }
            }
        }
    }
}
