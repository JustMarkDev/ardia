use crate::import_readers::dia_tabs::DiaTabsResult;
use crate::import_run::ReadProfile;
use ardia_ui::host_data::{ImportBrowserProfile, ImportPlan};
use std::path::Path;

pub fn dia_tabs_from_dia() -> Option<Result<DiaTabsResult, String>> {
    None
}

pub fn read_safari(_plan: &ImportPlan, _home: Option<&Path>) -> Result<ReadProfile, String> {
    Err("Safari can only be imported on a Mac".into())
}

pub fn read_dia_sidebar(
    _plan: &ImportPlan,
    _profile: &ImportBrowserProfile,
    _tabs_key: Option<&crate::import_readers::chromium_sessions::SessionKey>,
    _asks: bool,
    _app_kinds: &[&str],
    _read: &mut ReadProfile,
) {
}
