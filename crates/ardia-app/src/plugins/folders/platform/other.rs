use std::path::PathBuf;

pub(in crate::plugins::folders) fn named_home() -> Option<std::ffi::OsString> {
    std::env::var_os("HOME")
}

pub fn account_home() -> Option<PathBuf> {
    None
}
