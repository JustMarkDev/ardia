use std::path::PathBuf;
use std::sync::Arc;

use super::{CalendarHub, CalendarSource, FixtureSource};
use crate::coordinator::AppCoordinator;
use crate::live::now_ms;

pub(super) const HAS_SYSTEM_SOURCE: bool = false;

pub(super) fn system_source() -> Arc<dyn CalendarSource> {
    Arc::new(FixtureSource::new(PathBuf::new(), now_ms()))
}

pub(super) fn note_initial_activity(hub: &CalendarHub, app: &AppCoordinator) {
    if cfg!(any(target_os = "linux", windows)) {
        hub.note_app_active(app.config.background || app.platform_focus_window().is_some());
    }
}

pub fn open_privacy_settings() {}
