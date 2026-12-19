use crate::adopt::{Choice, Dialog};
use std::path::PathBuf;

pub(crate) fn cache_root(named: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    if ardia_platform::OsKind::current().is_windows() {
        Some(named("LOCALAPPDATA")?.join("Ardia GPUI").join("Cache"))
    } else {
        Some(
            named("XDG_CACHE_HOME")
                .or_else(|| named("HOME").map(|home| home.join(".cache")))?
                .join("ardia-gpui"),
        )
    }
}

#[cfg(unix)]
pub(crate) fn executable_of(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

pub(crate) fn ask(_: &Dialog) -> Choice {
    Choice::Quit
}

pub(crate) fn copy_text(_: &str) {}

pub(crate) fn alert(_: &str, _: &str) {}
