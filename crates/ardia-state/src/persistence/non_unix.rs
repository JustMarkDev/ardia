use std::fs::{DirBuilder, OpenOptions};

pub(super) fn read_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true);
    options
}

pub(super) fn private_new_file() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    options
}

pub(super) fn directory(_mode: u32) -> DirBuilder {
    DirBuilder::new()
}
