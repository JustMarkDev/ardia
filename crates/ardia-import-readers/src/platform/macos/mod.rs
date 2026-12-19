use crate::FULL_DISK_ACCESS_SETTINGS;

pub mod dia_sidebar;
pub mod safari;
pub mod safari_cookies;

pub fn safari_has_access(home: &std::path::Path) -> bool {
    safari::has_access(home)
}

pub fn open_full_disk_access_settings() {
    if let Err(problem) = std::process::Command::new("/usr/bin/open")
        .arg(FULL_DISK_ACCESS_SETTINGS)
        .spawn()
    {
        log::warn!(target: "ardia_import_readers", "Full Disk Access settings didn't open: {problem}");
    }
}

#[link(name = "sqlite3")]
unsafe extern "C" {}

#[path = "../../chromium_search_engine/macos.rs"]
pub(crate) mod search_engine;

#[cfg(test)]
mod tests;
