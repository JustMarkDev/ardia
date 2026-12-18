use ardia_ui::window::swipe_overlay::SwipeHaptic;

pub fn haptic(_pattern: SwipeHaptic) {}

pub(super) fn system_swipe_enabled() -> bool {
    false
}

pub(super) fn install_monitor() {}
