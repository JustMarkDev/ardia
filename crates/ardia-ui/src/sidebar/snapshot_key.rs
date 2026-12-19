#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SnapshotKey<Content, PipTabs> {
    pub content: Content,
    pub pip_tabs: PipTabs,
    pub scale: u32,
    pub epoch: (u64, u64),
}

impl<Content, PipTabs> SnapshotKey<Content, PipTabs> {
    pub fn can_replay(&self, scale: u32, epoch: (u64, u64), a11y: bool) -> bool {
        !a11y && self.scale == scale && self.epoch == epoch
    }
}

#[cfg(any(test, kani))]
fn check(captured: u8, requested: u8, prepaint: u8) {
    let key = |bits: u8| SnapshotKey {
        content: (bits & 1, bits & 2, bits & 4),
        pip_tabs: (bits & 8 != 0, bits & 16 != 0),
        scale: u32::from(bits & 32),
        epoch: (u64::from(bits & 64), u64::from(bits & 128)),
    };
    let saved = key(captured);
    let next = key(requested);
    let actual = key(prepaint);
    let accessible = prepaint & 1 != 0;
    let hit = saved == next;
    assert_eq!(hit, captured == requested);
    let replay = hit && next.can_replay(actual.scale, actual.epoch, accessible);
    assert_eq!(
        replay,
        captured == requested && (captured ^ prepaint) & 0xe0 == 0 && !accessible
    );
}

#[cfg(kani)]
#[kani::proof]
fn replay_requires_unchanged_content_badges_and_display() {
    check(kani::any(), kani::any(), kani::any());
}

#[test]
fn all_snapshot_transitions() {
    for captured in 0..=u8::MAX {
        for requested in 0..=u8::MAX {
            for display in 0u8..16 {
                check(captured, requested, display.rotate_right(3));
            }
        }
    }
}
