use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::NSString;

use super::{
    CFRelease, CGWindowListCopyWindowInfo, EXCLUDE_DESKTOP_ELEMENTS, Listed, ON_SCREEN_ONLY,
};

fn number_for(entry: &AnyObject, key: &str) -> Option<i64> {
    let key = NSString::from_str(key);
    let value: Option<Retained<AnyObject>> = unsafe { msg_send![entry, objectForKey: &*key] };
    value.map(|value| unsafe { msg_send![&*value, longLongValue] })
}

fn string_for(entry: &AnyObject, key: &str) -> Option<String> {
    let key = NSString::from_str(key);
    let value: Option<Retained<NSString>> = unsafe { msg_send![entry, objectForKey: &*key] };
    value.map(|value| value.to_string())
}

pub(super) fn on_screen_windows() -> Vec<Listed> {
    let list = unsafe { CGWindowListCopyWindowInfo(ON_SCREEN_ONLY | EXCLUDE_DESKTOP_ELEMENTS, 0) };
    if list.is_null() {
        return Vec::new();
    }
    let list_ref = unsafe { &*list };
    let count: usize = unsafe { msg_send![list_ref, count] };
    let mut infos = Vec::with_capacity(count);
    for index in 0..count {
        let entry: *mut AnyObject = unsafe { msg_send![list_ref, objectAtIndex: index] };
        let Some(entry) = (unsafe { entry.as_ref() }) else {
            continue;
        };
        let (Some(number), Some(owner), Some(layer)) = (
            number_for(entry, "kCGWindowNumber"),
            number_for(entry, "kCGWindowOwnerPID"),
            number_for(entry, "kCGWindowLayer"),
        ) else {
            continue;
        };
        let window_server =
            string_for(entry, "kCGWindowOwnerName").as_deref() == Some("Window Server");
        infos.push(Listed {
            number,
            owner: owner as i32,
            layer,
            window_server,
        });
    }
    unsafe { CFRelease(list.cast()) };
    infos
}
