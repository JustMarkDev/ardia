use ardia_state::TabId;

pub fn seen(_: &TabId) -> bool {
    true
}

pub fn full_screen_state(_: &TabId) -> isize {
    0
}

pub fn held_in_full_screen(_: &TabId, _: isize) -> Option<bool> {
    None
}

pub fn on_tab(_: &TabId) -> bool {
    true
}

pub fn full_screen_changed() {}

pub fn window_seen(_: ardia_engine::NativeWindowHandle) -> Option<bool> {
    None
}

pub fn watch(_: impl Fn(bool) + 'static) {}
