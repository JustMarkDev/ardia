use std::collections::HashSet;

use x11rb::protocol::xproto;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct FamilyChanges {
    pub(crate) lift: Vec<xproto::Window>,
    pub(crate) release: Vec<xproto::Window>,
    pub(crate) lifted: HashSet<xproto::Window>,
}

pub(crate) fn family_changes(
    any_kept_on_top: bool,
    family: &[xproto::Window],
    lifted: &HashSet<xproto::Window>,
) -> FamilyChanges {
    if any_kept_on_top {
        FamilyChanges {
            lift: family
                .iter()
                .copied()
                .filter(|window| !lifted.contains(window))
                .collect(),
            release: Vec::new(),
            lifted: family.iter().copied().collect(),
        }
    } else {
        FamilyChanges {
            lift: Vec::new(),
            release: family
                .iter()
                .copied()
                .filter(|window| lifted.contains(window))
                .collect(),
            lifted: HashSet::new(),
        }
    }
}

pub(crate) fn is_family(pid: Option<u32>, own_pid: u32) -> bool {
    pid == Some(own_pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_process_windows_join_a_kept_on_top_layer_and_leave_it_with_the_last_one() {
        let none = HashSet::new();
        let changes = family_changes(true, &[7, 9], &none);
        assert_eq!(changes.lift, vec![7, 9]);
        assert!(changes.release.is_empty());
        assert_eq!(changes.lifted, HashSet::from([7, 9]));

        let again = family_changes(true, &[7, 9, 11], &changes.lifted);
        assert_eq!(
            again.lift,
            vec![11],
            "a window already lifted isn't asked twice"
        );
        assert_eq!(again.lifted, HashSet::from([7, 9, 11]));

        let closed = family_changes(true, &[9], &again.lifted);
        assert!(closed.lift.is_empty());
        assert_eq!(
            closed.lifted,
            HashSet::from([9]),
            "a closed window is forgotten"
        );

        let released = family_changes(false, &[9, 13], &closed.lifted);
        assert!(released.lift.is_empty());
        assert_eq!(
            released.release,
            vec![9],
            "only the windows this client lifted go back, never one the person pinned"
        );
        assert!(released.lifted.is_empty());
    }

    #[test]
    fn only_windows_of_this_process_count_as_family() {
        assert!(is_family(Some(42), 42));
        assert!(!is_family(Some(43), 42));
        assert!(!is_family(None, 42));
    }
}
