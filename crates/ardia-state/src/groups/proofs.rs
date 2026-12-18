use super::*;

#[kani::proof]
#[kani::stub(std::hash::RandomState::new, crate::proofs::hash_seed)]
#[kani::stub(<std::hash::RandomState as std::hash::BuildHasher>::build_hasher, crate::proofs::hasher)]
#[kani::unwind(3)]
fn group_cycles() {
    let mut groups = Groups::with_capacity_and_hasher(1, crate::proofs::hash_seed());
    let id = GroupId::new("a");
    let mut group = TabGroup::new(
        id.clone(),
        WindowId::default(),
        ProfileId::default(),
        vec![],
        0,
    );
    group.parent_id = match kani::any::<u8>() {
        0 => None,
        1 => Some(id.clone()),
        _ => Some(GroupId::new("missing")),
    };
    std::mem::forget(groups.insert(id, Arc::new(group)));
    let depths = depths_by_index(&groups);
    assert!(depths.len() == 1 && depths[0] == 0);
    std::mem::forget(groups);
}
