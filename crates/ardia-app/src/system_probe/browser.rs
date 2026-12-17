pub const SETTINGS_CAN_CHANGE_SYSTEM: bool = false;

pub fn app_version() -> Option<String> {
    None
}

pub fn is_default_browser() -> bool {
    false
}

pub fn make_default_browser(done: impl FnOnce() + Send + 'static) {
    done();
}
