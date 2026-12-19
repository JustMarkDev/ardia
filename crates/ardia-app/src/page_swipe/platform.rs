use ardia_ui::window::swipe_overlay::SwipeHaptic;

pub fn haptic(_pattern: SwipeHaptic) {}

pub(crate) fn system_swipe_enabled() -> bool {
    false
}

pub(crate) fn install_monitor() {}
