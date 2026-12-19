use super::*;

fn check_follow(held: bool, destination: u8) {
    let mut pager = SwipePager::profiles();
    pager.holding = held;
    pager.drop_gesture();
    pager.place(destination as f32);
    assert!(!pager.engaged());
    assert!(!pager.animating());
    assert_eq!(pager.last_position(), destination as f32);
}

#[cfg(kani)]
#[kani::proof]
fn immediate_profile_follow() {
    check_follow(kani::any(), kani::any());
}

#[test]
fn all_immediate_follows() {
    for destination in 0..=u8::MAX {
        check_follow(true, destination);
        check_follow(false, destination);
    }
}
