pub fn safari_has_access(_home: &std::path::Path) -> bool {
    false
}

pub fn open_full_disk_access_settings() {}

use libsqlite3_sys as _;

#[path = "../chromium_search_engine/platform.rs"]
pub(crate) mod search_engine;
