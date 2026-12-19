pub(super) fn reorder<T>(panes: &mut [T], from: usize, to: usize) {
    if from >= panes.len() {
        return;
    }
    let to = to.min(panes.len() - 1);
    let mut at = from;
    while at != to {
        let next = if at < to { at + 1 } else { at - 1 };
        panes.swap(at, next);
        at = next;
    }
}

#[cfg(any(kani, test))]
fn check_order(count: usize, from: usize, to: usize) {
    let panes = &[0u8, 1, 2][..count];
    let mut original = [0u8, 1, 2];
    let order = &mut original[..count];
    reorder(order, from, to);
    if from >= count {
        assert_eq!(order, panes);
        return;
    }
    let slot = to.min(count - 1);
    assert_eq!(order[slot], panes[from]);
    for (i, &pane) in order.iter().enumerate() {
        if i != slot {
            let rest = i - usize::from(i > slot);
            assert_eq!(pane, panes[rest + usize::from(rest >= from)]);
        }
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(4)]
fn pane_drop() {
    check_order(kani::any::<usize>() % 4, kani::any(), kani::any());
}

#[test]
fn every_pane_drop_preserves_the_other_panes_in_order() {
    let indices = [0, 1, 2, 3, usize::MAX];
    for count in 0..=3 {
        for from in indices {
            for to in indices {
                check_order(count, from, to);
            }
        }
    }
}
