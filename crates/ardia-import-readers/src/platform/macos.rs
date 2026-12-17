use super::{FULL_DISK_ACCESS_SETTINGS, safari};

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
