use std::path::Path;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::NSString;

use super::BOOK;

pub fn use_defaults_dir(dir: Option<&Path>) {
    BOOK.with(|book| {
        let mut book = book.borrow_mut();
        book.defaults_dir = dir.map(Path::to_path_buf);
        book.defaults = None;
    });
}

fn bundle_id() -> String {
    unsafe {
        let bundle: *mut AnyObject = msg_send![objc2::class!(NSBundle), mainBundle];
        if bundle.is_null() {
            return "dev.ardia.browser".into();
        }
        let id: *mut NSString = msg_send![bundle, bundleIdentifier];
        if id.is_null() {
            "dev.ardia.browser".into()
        } else {
            (*id).to_string()
        }
    }
}

fn defaults() -> Option<Retained<AnyObject>> {
    if let Some(known) = BOOK.with(|book| book.borrow().defaults.clone()) {
        return Some(known);
    }
    let dir = BOOK.with(|book| book.borrow().defaults_dir.clone());
    let made: Option<Retained<AnyObject>> = unsafe {
        match dir {
            Some(dir) => {
                let suite = dir.join("Preferences").join(bundle_id());
                let name = NSString::from_str(&suite.to_string_lossy());
                let alloc: *mut AnyObject = msg_send![objc2::class!(NSUserDefaults), alloc];
                let made: *mut AnyObject = msg_send![alloc, initWithSuiteName: &*name];
                Retained::from_raw(made)
            }
            None => msg_send![objc2::class!(NSUserDefaults), standardUserDefaults],
        }
    };
    let made = made?;
    BOOK.with(|book| book.borrow_mut().defaults = Some(made.clone()));
    Some(made)
}

pub(super) fn saved_string(key: &str) -> Option<Retained<NSString>> {
    let defaults = defaults()?;
    let key = NSString::from_str(key);
    unsafe { msg_send![&*defaults, stringForKey: &*key] }
}

pub(super) fn save_string(key: &str, value: &NSString) {
    let Some(defaults) = defaults() else {
        return;
    };
    let key = NSString::from_str(key);
    unsafe {
        let _: () = msg_send![&*defaults, setObject: value, forKey: &*key];
    }
}
