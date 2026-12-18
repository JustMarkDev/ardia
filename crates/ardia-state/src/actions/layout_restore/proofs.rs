use super::*;

#[kani::proof]
#[kani::unwind(34)]
fn layout_cycles() {
    use crate::saved_layout::LayoutGroup;
    let mut layout = SavedLayout::default();
    for _ in 0..3 {
        let parent: Option<usize> = kani::any();
        kani::assume(parent.is_none_or(|p| p < 3));
        layout.groups.push(LayoutGroup {
            parent,
            ..Default::default()
        });
    }
    let start: usize = kani::any();
    kani::assume(start < 3);
    let mut expected = None;
    let mut at = start;
    for _ in 0..3 {
        match layout.groups[at].parent {
            None => {
                expected = Some(at);
                break;
            }
            Some(next) => at = next,
        }
    }
    assert_eq!(root_of(&layout, start).ok(), expected);
}

#[kani::proof]
#[kani::unwind(35)]
fn layout_depth_limit() {
    use crate::saved_layout::LayoutGroup;
    let mut layout = std::mem::ManuallyDrop::new(SavedLayout {
        groups: Vec::with_capacity(groups::MAX_GROUP_DEPTH + 2),
        ..Default::default()
    });
    let over: bool = kani::any();
    for i in 0..=groups::MAX_GROUP_DEPTH + 1 {
        layout.groups.push(LayoutGroup {
            parent: (i < groups::MAX_GROUP_DEPTH || (i == groups::MAX_GROUP_DEPTH && over))
                .then_some(i + 1),
            ..Default::default()
        });
    }
    assert_eq!(
        root_of(&layout, 0).ok(),
        (!over).then_some(groups::MAX_GROUP_DEPTH)
    );
}
