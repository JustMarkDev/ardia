use std::path::Path;

pub(super) fn link(target: &Path, at: &Path) -> bool {
    std::os::windows::fs::symlink_file(target, at).is_ok()
}

const SHARE_READ_AND_WRITE: u32 = 3;

pub(super) fn while_undeletable(file: &Path, work: impl FnOnce()) {
    use std::os::windows::fs::OpenOptionsExt;
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ_AND_WRITE)
        .open(file)
        .expect("the note opens");
    work();
    drop(held);
}
