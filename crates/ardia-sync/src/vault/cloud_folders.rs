use std::path::Path;
use std::sync::Arc;

pub trait Ubiquity: Send + Sync {
    fn downloading(&self, path: &Path) -> bool;
    fn start_download(&self, path: &Path);
}

pub struct PlainFolders;

impl Ubiquity for PlainFolders {
    fn downloading(&self, _path: &Path) -> bool {
        false
    }

    fn start_download(&self, _path: &Path) {}
}

#[cfg(target_os = "macos")]
pub struct ICloudFolders;

#[cfg(target_os = "macos")]
impl Ubiquity for ICloudFolders {
    fn downloading(&self, path: &Path) -> bool {
        use objc2_foundation::{NSString, NSURL};
        let Some(text) = path.to_str() else {
            return false;
        };
        let url = NSURL::fileURLWithPath(&NSString::from_str(text));
        let ubiquitous = resource(&url, "NSURLIsUbiquitousItemKey")
            .and_then(|v| v.downcast::<objc2_foundation::NSNumber>().ok())
            .is_some_and(|n| n.boolValue());
        if !ubiquitous {
            return false;
        }
        let status = resource(&url, "NSURLUbiquitousItemDownloadingStatusKey")
            .and_then(|v| v.downcast::<NSString>().ok())
            .map(|s| s.to_string());
        status.is_some_and(|s| s != "NSURLUbiquitousItemDownloadingStatusCurrent")
    }

    fn start_download(&self, path: &Path) {
        use objc2::msg_send;
        use objc2_foundation::{NSFileManager, NSString, NSURL};
        let Some(text) = path.to_str() else { return };
        let url = NSURL::fileURLWithPath(&NSString::from_str(text));
        let manager = NSFileManager::defaultManager();
        let mut problem: *mut objc2_foundation::NSError = std::ptr::null_mut();
        let _: bool = unsafe {
            msg_send![&*manager, startDownloadingUbiquitousItemAtURL: &*url, error: &mut problem]
        };
    }
}

#[cfg(target_os = "macos")]
fn resource(
    url: &objc2_foundation::NSURL,
    key: &str,
) -> Option<objc2::rc::Retained<objc2::runtime::AnyObject>> {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_foundation::NSString;
    let key = NSString::from_str(key);
    let mut value: *mut AnyObject = std::ptr::null_mut();
    let mut problem: *mut objc2_foundation::NSError = std::ptr::null_mut();
    let ok: bool =
        unsafe { msg_send![url, getResourceValue: &mut value, forKey: &*key, error: &mut problem] };
    if !ok || value.is_null() {
        return None;
    }
    unsafe { Retained::retain(value) }
}

pub fn ubiquity() -> Arc<dyn Ubiquity> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(ICloudFolders)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Arc::new(PlainFolders)
    }
}
