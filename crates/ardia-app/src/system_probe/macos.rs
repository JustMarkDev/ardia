use crate::system_probe::LoginItem;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{class, msg_send};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSString, NSURL};

pub const SETTINGS_CAN_CHANGE_SYSTEM: bool = true;

pub fn login_item_supported() -> bool {
    true
}

#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

fn main_app_service() -> Option<Retained<AnyObject>> {
    let class: &AnyClass = AnyClass::get(c"SMAppService")?;
    unsafe { msg_send![class, mainAppService] }
}

fn bundle_url() -> Option<Retained<NSURL>> {
    let bundle: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSBundle), mainBundle] };
    let bundle = bundle?;
    unsafe { msg_send![&*bundle, bundleURL] }
}

fn standardized_path(url: &NSURL) -> Option<String> {
    let standard: Option<Retained<NSURL>> = unsafe { msg_send![url, standardizedURL] };
    let path: Option<Retained<NSString>> = unsafe { msg_send![&*standard?, path] };
    path.map(|path| path.to_string())
}

pub fn is_default_browser() -> bool {
    let Some(app) = bundle_url() else {
        return false;
    };
    let Some(probe) = NSURL::URLWithString(&NSString::from_str("https://example.com")) else {
        return false;
    };
    let workspace = NSWorkspace::sharedWorkspace();
    let handler: Option<Retained<NSURL>> =
        unsafe { msg_send![&*workspace, URLForApplicationToOpenURL: &*probe] };
    match (handler, standardized_path(&app)) {
        (Some(handler), Some(app)) => standardized_path(&handler).as_deref() == Some(&app),
        _ => false,
    }
}

pub fn make_default_browser(done: impl FnOnce() + Send + 'static) {
    let Some(app) = bundle_url() else {
        return done();
    };
    let done = std::sync::Arc::new(parking_lot::Mutex::new(Some(
        Box::new(done) as Box<dyn FnOnce() + Send>
    )));
    let finish = move || {
        if let Some(done) = done.lock().take() {
            done();
        }
    };
    let secure_app = app.clone();
    let carried = crate::counted::carried();
    let then_https: block2::RcBlock<dyn Fn(*mut AnyObject)> = block2::RcBlock::new(
        move |error: *mut AnyObject| {
            let _counting = carried.enter();
            if !error.is_null() {
                return finish();
            }
            let finish = finish.clone();
            let carried = crate::counted::carried();
            let finished: block2::RcBlock<dyn Fn(*mut AnyObject)> =
                block2::RcBlock::new(move |_: *mut AnyObject| {
                    let _counting = carried.enter();
                    finish()
                });
            let workspace = NSWorkspace::sharedWorkspace();
            let scheme = NSString::from_str("https");
            let _: () = unsafe {
                msg_send![&*workspace, setDefaultApplicationAtURL: &*secure_app, toOpenURLsWithScheme: &*scheme, completionHandler: &*finished]
            };
        },
    );
    let workspace = NSWorkspace::sharedWorkspace();
    let scheme = NSString::from_str("http");
    let _: () = unsafe {
        msg_send![&*workspace, setDefaultApplicationAtURL: &*app, toOpenURLsWithScheme: &*scheme, completionHandler: &*then_https]
    };
}

pub fn app_version() -> Option<String> {
    let bundle: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSBundle), mainBundle] };
    let bundle = bundle?;
    let key = NSString::from_str("CFBundleShortVersionString");
    let value: Option<Retained<AnyObject>> =
        unsafe { msg_send![&*bundle, objectForInfoDictionaryKey: &*key] };
    let value = value?;
    let is_string: bool = unsafe { msg_send![&*value, isKindOfClass: class!(NSString)] };
    if !is_string {
        return None;
    }
    let text: Retained<NSString> = unsafe { Retained::cast_unchecked(value) };
    Some(text.to_string()).filter(|text| !text.is_empty())
}

pub fn login_item() -> LoginItem {
    if crate::system_probe::is_login_item_isolated() {
        return LoginItem::NotRegistered;
    }
    let Some(service) = main_app_service() else {
        return LoginItem::NotRegistered;
    };
    let status: isize = unsafe { msg_send![&*service, status] };
    LoginItem::from_status(status)
}

pub fn set_open_at_login(on: bool) -> bool {
    if crate::system_probe::is_login_item_isolated() {
        log::info!("open-at-login: refused in a scratch data-dir instance");
        return false;
    }
    let Some(service) = main_app_service() else {
        return false;
    };
    let mut error: *mut AnyObject = std::ptr::null_mut();
    let done: bool = if on {
        unsafe { msg_send![&*service, registerAndReturnError: &mut error] }
    } else {
        unsafe { msg_send![&*service, unregisterAndReturnError: &mut error] }
    };
    done
}
