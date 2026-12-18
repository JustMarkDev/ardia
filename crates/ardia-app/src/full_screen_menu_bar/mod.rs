#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "stub.rs")]
mod platform;

pub use platform::*;

#[cfg(any(target_os = "macos", test))]
mod visibility;

pub fn watch(coordinator: &crate::coordinator::AppCoordinator) {
    let me = coordinator.weak();
    platform::watch(move || {
        if let Some(me) = me.upgrade() {
            me.signal.emit(ardia_ui::host_data::HostTopics::MENU_BAR);
        }
    });
}
