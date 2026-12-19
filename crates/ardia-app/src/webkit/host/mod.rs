use crate::coordinator::AppCoordinator;

use crate::platform::webkit_host as platform;
pub(super) use platform::{activate_on_click, carry_host_zoom, install_notification_responder};
pub(crate) use platform::{post_plugin_frame, post_plugin_scripts};

pub(crate) struct Adapter;

pub(super) fn install() {
    ardia_webkit::host::install(&Adapter);
}

pub(crate) fn capture(coordinator: &AppCoordinator, profile: String, origin: String, id: u64) {
    coordinator.post(move |c| {
        c.load_webkit_answers(&profile, &origin, move |c| {
            c.webkit_capture_answers_loaded(id)
        })
    });
}
