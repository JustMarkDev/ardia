use std::path::PathBuf;
use std::sync::Arc;

use ardia_platform::OsKind;

use super::{CalendarHub, CalendarSource, FixtureSource};
use crate::coordinator::AppCoordinator;
use crate::live::now_ms;

pub(super) const HAS_SYSTEM_SOURCE: bool = false;
const TRACKS_APP_ACTIVITY: bool = matches!(
    crate::platform::DESKTOP_OS,
    Some(OsKind::Linux | OsKind::Windows)
);

pub(super) fn system_source() -> Arc<dyn CalendarSource> {
    Arc::new(FixtureSource::new(PathBuf::new(), now_ms()))
}

pub(super) fn note_initial_activity(hub: &CalendarHub, app: &AppCoordinator) {
    if TRACKS_APP_ACTIVITY {
        hub.note_app_active(app.config.background || app.platform_focus_window().is_some());
    }
}

pub(crate) fn note_app_active(app: &AppCoordinator, active: bool) {
    if TRACKS_APP_ACTIVITY && let Some(hub) = super::hub() {
        hub.note_app_active(app.config.background || active);
    }
}

pub fn open_privacy_settings() {}
