use std::path::Path;

pub(super) fn link(target: &Path, at: &Path) -> bool {
    std::os::unix::fs::symlink(target, at).is_ok()
}

pub(super) fn while_undeletable(file: &Path, work: impl FnOnce()) {
    let folder = file.parent().expect("a folder");
    ardia_fs::fs_modes::set_mode(folder, 0o500).expect("a read-only folder");
    work();
    ardia_fs::fs_modes::set_mode(folder, 0o700).expect("a writable folder");
}
