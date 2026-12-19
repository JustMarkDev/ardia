use crate::coordinator::AppCoordinator;
use crate::system_permissions::{SettingsNotice, SystemAccess};
use ardia_state::WindowId;

pub fn location_access() -> SystemAccess {
    SystemAccess::Granted
}

pub fn ask_for_location() {}

pub fn notification_access(done: impl Fn(SystemAccess) + Send + Sync + 'static) {
    done(SystemAccess::Granted);
}

pub fn ask_for_notifications() {}

pub fn bundle_id() -> String {
    String::new()
}

impl AppCoordinator {
    pub(crate) fn point_to_settings(&self, _window: Option<WindowId>, notice: SettingsNotice) {
        log::info!("{}", notice.title);
    }
}
