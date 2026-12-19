use crate::platform::full_screen_menu_bar as platform;

pub use platform::*;

pub fn watch(coordinator: &crate::coordinator::AppCoordinator) {
    let me = coordinator.weak();
    platform::watch(move || {
        if let Some(me) = me.upgrade() {
            me.signal.emit(ardia_ui::host_data::HostTopics::MENU_BAR);
        }
    });
}
