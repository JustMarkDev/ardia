use ardia_ui::window::swipe_overlay::{DetentWeight, SwipeHaptic};

pub fn haptic(_pattern: SwipeHaptic) {}

pub fn detent(_fallback: SwipeHaptic, _weight: DetentWeight) {}

pub(crate) fn system_swipe_enabled() -> bool {
    false
}

pub(crate) fn install_monitor() {}
