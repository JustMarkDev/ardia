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

#[test]
fn settings_is_offered_login_item_on_linux_and_windows_but_not_default_browser() {
    use super::*;

    DEFAULT_BROWSER.reprobe(is_default_browser);
    let probed = reprobe_login_item();
    assert!(DEFAULT_BROWSER.known.lock().is_some());
    assert!(LOGIN_ITEM.known.lock().is_some());
    assert_eq!(cached_default_browser(|| {}), None);
    if login_item_supported() {
        assert_eq!(cached_login_item(|| {}), Some(probed));
    } else {
        assert_eq!(cached_login_item(|| {}), None);
    }
}
