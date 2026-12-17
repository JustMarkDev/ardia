use std::fs::{Metadata, OpenOptions};

pub(super) fn is_reparse(meta: &Metadata) -> bool {
    meta.file_type().is_symlink()
}

pub(super) fn open_flags(_: &mut OpenOptions) {}

pub(super) fn lock_flags(_: &mut OpenOptions) {}

pub(in crate::user_scripts) fn stamp_of(meta: &Metadata) -> String {
    let modified = meta
        .modified()
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos());
    format!("{}:{modified}", meta.len())
}
