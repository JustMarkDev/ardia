use std::collections::HashMap;

use ardia_state::TabId;

pub(super) type ShownToasts<T> = smallvec::SmallVec<[T; ardia_state::windows::MAX_TOASTS + 1]>;

pub(super) fn keep_tabs<V>(listed: &mut Vec<TabId>, shown: &HashMap<TabId, V>) -> bool {
    if listed.len() == shown.len() && listed.iter().all(|tab| shown.contains_key(tab)) {
        return false;
    }
    listed.clear();
    listed.extend(shown.keys().cloned());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_tabs_change_only_when_the_attached_set_does() {
        let shown = |ids: &[&str]| -> HashMap<TabId, ()> {
            ids.iter().map(|id| (TabId::new(id), ())).collect()
        };
        let mut listed = Vec::with_capacity(4);
        assert!(keep_tabs(&mut listed, &shown(&["a", "b"])));
        let buffer = listed.as_ptr();
        assert!(!keep_tabs(&mut listed, &shown(&["b", "a"])));
        assert!(keep_tabs(&mut listed, &shown(&["a", "c"])));
        assert!(keep_tabs(&mut listed, &shown(&["a"])));
        assert_eq!(listed, vec![TabId::new("a")]);
        assert!(keep_tabs(&mut listed, &shown(&[])));
        assert!(listed.is_empty());
        assert_eq!(listed.as_ptr(), buffer, "the list reuses its buffer");
    }
}
