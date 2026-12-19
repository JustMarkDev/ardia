pub use crate::platform::browser_settings::{
    SETTINGS_CAN_CHANGE_SYSTEM, app_version, is_default_browser, make_default_browser,
};
use crate::system_probe::LoginItem;

pub fn login_item_supported() -> bool {
    false
}

pub fn login_item() -> LoginItem {
    LoginItem::NotRegistered
}

pub fn set_open_at_login(_on: bool) -> bool {
    false
}
