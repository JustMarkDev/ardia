pub(super) fn group_members<T: Clone>(tabs: &[T]) -> Vec<T> {
    tabs.to_vec()
}

pub(super) fn has_unnamed<T: PartialEq>(named: &[T], fresh: &[T]) -> bool {
    fresh != named && fresh.iter().any(|tab| !named.contains(tab))
}

#[cfg(test)]
fn check_membership(before: u8, after: u8) {
    let members: [&[u8]; 8] = [&[], &[0], &[1], &[0, 1], &[2], &[0, 2], &[1, 2], &[0, 1, 2]];
    let named = group_members(members[before as usize]);
    let fresh = group_members(members[after as usize]);
    assert_eq!(has_unnamed(&named, &fresh), after & !before != 0);
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn group_confirmation() {
    let [a, b, c, d]: [u8; 4] = kani::any();
    let named = group_members(&[a, b]);
    let fresh = group_members(&[c, d]);
    assert_eq!(
        has_unnamed(&named, &fresh),
        (c != a && c != b) || (d != a && d != b)
    );
}

#[test]
fn all_membership_changes() {
    for before in 0..8 {
        for after in 0..8 {
            check_membership(before, after);
        }
    }
}
