use super::{Carry, carry_plan};

const TABS: u8 = 4;
const GROUPS: usize = 3;

fn members_of(mask: u8) -> u8 {
    mask & ((1 << TABS) - 1)
}

#[kani::proof]
#[kani::unwind(5)]
fn moving_tabs_across_windows_never_drops_or_orphans_a_group() {
    let members: [u8; GROUPS] = [
        members_of(kani::any()),
        members_of(kani::any()),
        members_of(kani::any()),
    ];
    let parents: [Option<usize>; GROUPS] = [kani::any(), kani::any(), kani::any()];
    for (i, parent) in parents.iter().enumerate() {
        kani::assume(members[i] != 0);
        if let Some(p) = *parent {
            kani::assume(p < GROUPS && p != i);
            kani::assume(members[i] & !members[p] == 0);
        }
    }
    for i in 0..GROUPS {
        if let Some(p) = parents[i] {
            kani::assume(parents[p] != Some(i));
            if let Some(q) = parents[p] {
                kani::assume(q != i && parents[q] != Some(i) && parents[q] != Some(p));
            }
        }
    }
    let moved = members_of(kani::any());
    let arrived = moved & members_of(kani::any());
    let covered: [bool; GROUPS] = [
        members[0] & !arrived == 0,
        members[1] & !arrived == 0,
        members[2] & !arrived == 0,
    ];
    let plan = carry_plan(&covered, &parents);
    assert!(plan.len() == GROUPS);
    for i in 0..GROUPS {
        let stays: u8 = members[i] & !arrived;
        match plan[i] {
            Carry::Lands { parent } => {
                assert!(stays == 0);
                if let Some(p) = parent {
                    assert!(plan[p] != Carry::Stays);
                    assert!(parents[i] == Some(p));
                    assert!(members[i] & !members[p] == 0);
                    assert!(plan[p] != Carry::Lands { parent: Some(i) });
                }
            }
            Carry::Stays => assert!(stays != 0),
        }
    }
}
