use std::fs::File;
use std::path::PathBuf;

pub(super) type Root = PathBuf;

pub(super) fn open_root_dir(root: PathBuf) -> Root {
    root
}

pub(super) fn open_beneath(_root: &Root, _parts: &[&str]) -> Option<File> {
    None
}
