use std::path::{Path, PathBuf};

pub const USES_BROWSER_LAUNCHER: bool = false;

pub fn program_dirs(_: &Path, home: &Path) -> (PathBuf, PathBuf) {
    (
        home.join("Library/Application Support/Ardia/Programs"),
        home.join(".local/bin"),
    )
}
