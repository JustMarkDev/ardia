use std::path::{Path, PathBuf};

pub const USES_BROWSER_LAUNCHER: bool = false;

pub fn program_dirs(data_dir: &Path, _: &Path) -> (PathBuf, PathBuf) {
    (data_dir.join("Programs"), data_dir.join("bin"))
}
