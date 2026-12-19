pub(crate) fn members(group: i32) -> Vec<i32> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<i32>().ok())
        .filter(|pid| {
            std::fs::read(format!("/proc/{pid}/stat")).is_ok_and(|stat| live_in_group(&stat, group))
        })
        .collect()
}

fn live_in_group(stat: &[u8], group: i32) -> bool {
    use crate::plugins::os_fs::{is_live_state, stat_fields};
    let Some(mut fields) = stat_fields(stat) else {
        return false;
    };
    let (Some(state), Some(pgrp)) = (fields.next(), fields.nth(1)) else {
        return false;
    };
    is_live_state(state)
        && std::str::from_utf8(pgrp).is_ok_and(|pgrp| pgrp.parse::<i32>() == Ok(group))
}

#[test]
fn a_linux_group_counts_only_its_live_members() {
    let running = b"4242 (my (step) 1) S 1 4242 4242 0 -1";
    assert!(live_in_group(running, 4242));
    assert!(!live_in_group(running, 7));
    let zombie = b"4243 (step) Z 4242 4242 4242 0 -1";
    assert!(!live_in_group(zombie, 4242));
    let dead = b"4244 (step) X 4242 4242 4242 0 -1";
    assert!(!live_in_group(dead, 4242));
    assert!(!live_in_group(b"4245 (step", 4242));
    let not_utf8 = b"4246 (\xff\xfe) S 4242 4242 4242 0 -1";
    assert!(live_in_group(not_utf8, 4242));
}
