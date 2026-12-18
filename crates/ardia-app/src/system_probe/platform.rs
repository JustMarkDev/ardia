use super::LoginItem;
pub use super::browser::{
    SETTINGS_CAN_CHANGE_SYSTEM, app_version, is_default_browser, make_default_browser,
};

pub fn login_item_supported() -> bool {
    false
}

pub fn login_item() -> LoginItem {
    LoginItem::NotRegistered
}

pub fn set_open_at_login(_on: bool) -> bool {
    false
}
