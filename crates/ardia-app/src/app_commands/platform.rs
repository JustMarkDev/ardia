pub(crate) use crate::native_ui::shell::open_link as open_external;

pub(crate) fn info_string(_key: &str) -> Option<String> {
    None
}

pub fn arrange_in_front(cx: &mut gpui::App) {
    for handle in cx.windows() {
        let _ = handle.update(cx, |_, window, _| window.activate_window());
    }
}

pub(crate) fn show_about_panel(coordinator: &crate::coordinator::AppCoordinator) {
    coordinator.effect(crate::coordinator::ShellEffect::open_settings(Some(
        ardia_ui::settings::SettingsDestination::about(),
    )));
}
